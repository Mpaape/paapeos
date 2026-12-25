//! What a person gives the app and gets back (ADR 87, part 2): a plan to
//! read, with a choice the app offers, a day, a measure and an amount; the
//! cover of a bookmark, as a photograph; and a file of addresses.
//!
//! Plans and covers are of the person who made them and are kept in memory:
//! they are gone when the app stops. A file that no action claimed within an
//! hour is dropped.

use crate::{say, Bookmark, Bookmarks};
use paapeos_app_sdk::ui::{Block, Card, CardStyle, Choice, Field, FieldKind};
use paapeos_app_sdk::{
    form, picture, ActionAnswer, ActionRequest, AppError, Caller, Date, Decimal, FileSent,
    ScreenAnswer,
};
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How long a file waits for the action it was sent for.
const CLAIMED_WITHIN: Duration = Duration::from_secs(60 * 60);
/// The most files that wait, of everybody: each is at most 8 MB.
const WAITING_MAX: usize = 16;
/// The most covers of one person: each is at most 2 MB.
const COVERS_MAX: usize = 12;
/// The most addresses read from one file.
const ADDRESSES_MAX: usize = 200;

/// A file somebody sent and no action has claimed.
struct Waiting {
    handle: String,
    person: String,
    since: Instant,
    bytes: Vec<u8>,
}

/// What somebody plans to read.
#[derive(Clone)]
struct Plan {
    folder: &'static str,
    read_by: Date,
    minutes: Decimal,
    price: Option<Decimal>,
}

/// The cover somebody gave a bookmark.
struct Cover {
    person: String,
    /// The bookmark's title.
    title: String,
    /// What the card calls the picture.
    id: String,
    private: bool,
    bytes: Vec<u8>,
}

#[derive(Default)]
struct Kept {
    waiting: Vec<Waiting>,
    plans: HashMap<String, Plan>,
    covers: Vec<Cover>,
    /// The last number given to a file.
    last: u64,
}

/// What people gave the app.
#[derive(Default)]
pub struct Filing(Mutex<Kept>);

impl Filing {
    fn kept(&self) -> MutexGuard<'_, Kept> {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        kept.waiting
            .retain(|file| file.since.elapsed() < CLAIMED_WITHIN);
        kept
    }

    /// Keeps a file for the person who sent it, and names it.
    pub fn receive(&self, caller: &Caller, file: FileSent) -> Result<String, AppError> {
        let person = caller.person.clone().ok_or(AppError::NotFound)?;
        let mut kept = self.kept();
        if kept.waiting.len() >= WAITING_MAX {
            return Err(AppError::Failed("too many files wait".into()));
        }
        kept.last += 1;
        let handle = format!("{}-{}", file.param, kept.last);
        kept.waiting.push(Waiting {
            handle: handle.clone(),
            person,
            since: Instant::now(),
            bytes: file.bytes,
        });
        Ok(handle)
    }

    /// Whether the file `handle` is the person's and waits.
    fn holds(&self, person: &str, handle: Option<&str>) -> bool {
        self.kept()
            .waiting
            .iter()
            .any(|file| Some(file.handle.as_str()) == handle && file.person == person)
    }

    /// The file `handle` of the person, taken from those that wait.
    fn claim(&self, person: &str, handle: Option<&str>) -> Option<Vec<u8>> {
        let mut kept = self.kept();
        let at = kept
            .waiting
            .iter()
            .position(|file| Some(file.handle.as_str()) == handle && file.person == person)?;
        Some(kept.waiting.remove(at).bytes)
    }

    /// A picture, for the person whose it is and nobody else.
    pub fn picture(&self, caller: &Caller, id: &str) -> Result<Vec<u8>, AppError> {
        self.kept()
            .covers
            .iter()
            .find(|cover| cover.id == id && Some(&cover.person) == caller.person.as_ref())
            .map(|cover| cover.bytes.clone())
            .ok_or(AppError::NotFound)
    }
}

/// The folders a plan may be in: the app's own, so it offers them itself.
const FOLDERS: [(&str, [&str; 3]); 3] = [
    ("work", ["Work", "Trabajo", "Trabalho"]),
    ("study", ["Study", "Estudio", "Estudo"]),
    ("home", ["Home", "Casa", "Casa"]),
];

fn folder_name(caller: &Caller, id: &str) -> String {
    FOLDERS
        .iter()
        .find(|(known, _)| *known == id)
        .map_or_else(String::new, |(_, [en, es, pt])| say(caller, en, es, pt))
}

/// Offers `options` in the field `name` of a form.
fn offer(block: &mut Block, name: &str, options: Vec<Choice>) {
    if let Block::Form { fields, .. } = block {
        let asked: Option<&mut Field> = fields.iter_mut().find(|field| field.name == name);
        if let Some(field) = asked {
            field.kind = FieldKind::Choice { options };
        }
    }
}

/// The screen `filing`: what the person planned and their covers, then the
/// three forms.
pub fn screen(app: &Bookmarks, caller: &Caller) -> Result<ScreenAnswer, AppError> {
    let person = caller.person.clone().unwrap_or_default();
    let items = app.items().clone();
    let (plan, covers) = {
        let kept = app.filing.kept();
        let covers: Vec<(String, String, bool)> = kept
            .covers
            .iter()
            .filter(|cover| cover.person == person)
            .map(|cover| (cover.title.clone(), cover.id.clone(), cover.private))
            .collect();
        (kept.plans.get(&person).cloned(), covers)
    };
    let mut cards = Vec::new();
    if let Some(plan) = &plan {
        let mut lines = vec![format!("{} min", plan.minutes)];
        lines.extend(plan.price.as_ref().map(|price| format!("{price} EUR")));
        cards.push(Card {
            title: folder_name(caller, plan.folder),
            subtitle: Some(plan.read_by.to_string()),
            lines,
            ..Card::default()
        });
    }
    for (title, id, private) in covers {
        let alt = say(
            caller,
            &format!("Cover of {title}"),
            &format!("Portada de {title}"),
            &format!("Capa de {title}"),
        );
        let shown = picture(id, alt);
        cards.push(Card {
            title,
            picture: Some(if private { shown.private() } else { shown }),
            ..Card::default()
        });
    }
    let mut blocks = Vec::new();
    if !cards.is_empty() {
        blocks.push(Block::Cards {
            title: String::new(),
            style: CardStyle::Panel,
            cards,
        });
    }

    // The measure starts at the last one: paapeOS then draws a ruler.
    let minutes = plan.map_or_else(|| "30".to_string(), |plan| plan.minutes.to_string());
    let title = say(
        caller,
        "Plan to read",
        "Plan de lectura",
        "Plano de leitura",
    );
    let mut asked = form(&app.manifest, "plan", title, [("minutes", minutes)])?;
    let folders = FOLDERS.iter();
    let folders = folders.map(|(id, _)| Choice::new(*id, folder_name(caller, id)));
    offer(&mut asked, "folder", folders.collect());
    blocks.push(asked);
    if !items.is_empty() {
        let title = say(caller, "Cover", "Portada", "Capa");
        let mut asked = form(&app.manifest, "cover", title, [("private", "false")])?;
        // By its number and not its place, which another user may change.
        let named = items.iter().take(32);
        let named = named.map(|item| Choice::new(item.id.to_string(), item.title.clone()));
        offer(&mut asked, "bookmark", named.collect());
        blocks.push(asked);
    }
    let title = say(
        caller,
        "Addresses from a file",
        "Direcciones de un archivo",
        "Endereços de um arquivo",
    );
    let none: [(&str, &str); 0] = [];
    blocks.push(form(&app.manifest, "import", title, none)?);
    Ok(ScreenAnswer::new(blocks))
}

/// Carries out `plan`, `cover` and `import`; [`AppError::NotFound`] for any
/// other.
pub fn act(
    app: &Bookmarks,
    caller: &Caller,
    action: &str,
    request: &ActionRequest,
) -> Result<ActionAnswer, AppError> {
    let Some(person) = caller.person.clone() else {
        return Ok(ActionAnswer::failed(say(
            caller,
            "Only a user does this.",
            "Solo un usuario hace esto.",
            "Só um usuário faz isto.",
        )));
    };
    match action {
        "plan" => plan(app, caller, person, request),
        "cover" => cover(app, caller, person, request),
        "import" => import(app, caller, &person, request),
        _ => Err(AppError::NotFound),
    }
}

fn saved(caller: &Caller) -> ActionAnswer {
    ActionAnswer::succeeded(say(caller, "Saved.", "Guardado.", "Salvo."))
}

/// The file of a parameter is not there any more, or never was the caller's.
fn no_file(caller: &Caller, param: &str) -> ActionAnswer {
    let why = say(
        caller,
        "Send the file again.",
        "Envíe el archivo de nuevo.",
        "Envie o arquivo novamente.",
    );
    ActionAnswer::failed_at(param, why)
}

fn plan(
    app: &Bookmarks,
    caller: &Caller,
    person: String,
    request: &ActionRequest,
) -> Result<ActionAnswer, AppError> {
    let missing = || AppError::BadRequest("the plan is not whole".into());
    let folder = request.text("folder").unwrap_or_default();
    // paapeOS checked its form: that it is one of ours is for us to say.
    let Some((folder, _)) = FOLDERS.iter().find(|(id, _)| *id == folder) else {
        let why = say(
            caller,
            "This folder does not exist.",
            "Esta carpeta no existe.",
            "Esta pasta não existe.",
        );
        return Ok(ActionAnswer::failed_at("folder", why));
    };
    let plan = Plan {
        folder,
        read_by: request.date("read_by").ok_or_else(missing)?,
        minutes: request.decimal("minutes").ok_or_else(missing)?,
        price: request.decimal("price"),
    };
    app.filing.kept().plans.insert(person, plan);
    Ok(saved(caller))
}

fn cover(
    app: &Bookmarks,
    caller: &Caller,
    person: String,
    request: &ActionRequest,
) -> Result<ActionAnswer, AppError> {
    let id = request.text("bookmark").and_then(|id| id.parse().ok());
    let items = app.items().clone();
    let title = items.into_iter().find(|item| Some(item.id) == id);
    let title = title.map(|item| item.title);
    let Some(title) = title else {
        let why = say(
            caller,
            "This bookmark does not exist.",
            "Este marcador no existe.",
            "Este favorito não existe.",
        );
        return Ok(ActionAnswer::failed_at("bookmark", why));
    };
    let handle = request.file("picture").map(str::to_string);
    let Some(bytes) = app.filing.claim(&person, handle.as_deref()) else {
        return Ok(no_file(caller, "picture"));
    };
    let mut kept = app.filing.kept();
    kept.covers
        .retain(|cover| cover.person != person || cover.title != title);
    let mine = kept.covers.iter().filter(|cover| cover.person == person);
    if mine.count() >= COVERS_MAX {
        return Ok(ActionAnswer::failed(say(
            caller,
            "There are 12 covers already.",
            "Ya hay 12 portadas.",
            "Já existem 12 capas.",
        )));
    }
    kept.covers.push(Cover {
        person,
        title,
        id: handle.unwrap_or_default(),
        private: request.flag("private").unwrap_or_default(),
        bytes,
    });
    Ok(saved(caller))
}

fn import(
    app: &Bookmarks,
    caller: &Caller,
    person: &str,
    request: &ActionRequest,
) -> Result<ActionAnswer, AppError> {
    let handle = request.file("addresses");
    if !app.filing.holds(person, handle) {
        return Ok(no_file(caller, "addresses"));
    }
    let bytes = app.filing.claim(person, handle).unwrap_or_default();
    let text = String::from_utf8_lossy(&bytes);
    let mut items = app.items();
    let mut next = items.clone();
    for url in text.lines().map(str::trim).take(ADDRESSES_MAX) {
        let web = url.starts_with("https://") || url.starts_with("http://");
        let known = next.iter().any(|item| item.url == url || item.title == url);
        if web && !known && url.chars().count() <= 120 {
            next.push(Bookmark {
                title: url.to_string(),
                url: url.to_string(),
                added: Some(crate::now()),
                ..Bookmark::default()
            });
        }
    }
    crate::number(&mut next);
    let added = next.len() - items.len();
    if let Err(error) = app.save(&next) {
        return Ok(ActionAnswer::failed(error));
    }
    *items = next;
    Ok(ActionAnswer::succeeded(say(
        caller,
        &format!("{added} addresses were added."),
        &format!("Se añadieron {added} direcciones."),
        &format!("{added} endereços foram adicionados."),
    )))
}
