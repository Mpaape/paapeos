//! Sections: the groups of the navigation, as declared values.
//!
//! A section is data: an id, its name in English, Spanish and Portuguese, an
//! icon and a place in the order. The built-in ones are the modules of
//! paapeOS ([`Module`]), shipped as declarations by [`builtin`]; the owner
//! declares more in `[[sections]]`, and installed apps are placed in any of
//! them. A new section needs no code: every front end draws the catalog the
//! API serves (`GET /api/v1/sections`).
//!
//! An icon is a **name** from the front end's own set (`apps`, `media`,
//! `wallet`...), never a drawing: no markup an owner or an app writes ever
//! reaches a front end, and a front end draws a name it does not know as a
//! neutral shape.
//!
//! # Examples
//!
//! ```
//! use paapeos_core::sections::{SectionCatalog, SectionDeclaration};
//!
//! let finance: SectionDeclaration = toml::from_str(r#"
//!     id = "finance"
//!     icon = "wallet"
//!     order = 35
//!     names = { en = "Finance", es = "Finanzas", pt = "Finanças" }
//! "#)?;
//! let catalog = SectionCatalog::new(vec![finance])?;
//! assert_eq!(catalog.get("finance").map(|s| s.names.get("pt")), Some("Finanças"));
//! // Built-in sections keep their module and their order.
//! assert_eq!(catalog.all()[0].id.as_str(), "overview");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use crate::model::{Audience, Module, Principal};
use crate::personal::readers::{Reader, Readers};
use crate::service::Capability;
use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

/// The longest id of a section, an app, an icon or an event.
pub const ID_MAX: usize = 32;

/// Ids a section may not take: the addresses the server answers outside the
/// sections, and the ones kept for later.
pub const RESERVED: [&str; 14] = [
    "actions",
    "admin",
    "api",
    "assets",
    "healthz",
    "lang",
    "login",
    "logout",
    "mcp",
    "refresh",
    "sections",
    "settings",
    "theme",
    "well-known",
];

/// Whether `text` is a slug: a lowercase ASCII letter, then lowercase
/// letters, digits and `-`, from 2 to [`ID_MAX`] characters, not ending in
/// `-`.
///
/// # Examples
///
/// ```
/// use paapeos_core::sections::is_slug;
///
/// assert!(is_slug("personal-finance"));
/// assert!(!is_slug("Finance") && !is_slug("x") && !is_slug("a-") && !is_slug("../etc"));
/// ```
#[must_use]
pub fn is_slug(text: &str) -> bool {
    let bytes = text.as_bytes();
    (2..=ID_MAX).contains(&bytes.len())
        && bytes[0].is_ascii_lowercase()
        && bytes[bytes.len() - 1] != b'-'
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
}

/// The id of a section, such as `media` or `finance`. Always a
/// [slug](is_slug).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, schemars::JsonSchema)]
#[serde(transparent)]
pub struct SectionId(String);

impl SectionId {
    /// The id, when `text` is a slug.
    ///
    /// # Errors
    ///
    /// [`SectionError`] with [`SectionRule::Slug`] when it is not.
    pub fn new(text: &str) -> Result<SectionId, SectionError> {
        if is_slug(text) {
            Ok(SectionId(text.to_string()))
        } else {
            Err(SectionError::new("id", SectionRule::Slug))
        }
    }

    /// The id as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SectionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for SectionId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<SectionId, D::Error> {
        let text = String::deserialize(deserializer)?;
        SectionId::new(&text).map_err(serde::de::Error::custom)
    }
}

/// The name of an icon from the front end's own set, such as `media`. A
/// [slug](is_slug).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, schemars::JsonSchema)]
#[serde(transparent)]
pub struct IconName(String);

impl IconName {
    /// The name, when `text` is a slug.
    ///
    /// # Errors
    ///
    /// [`SectionError`] with [`SectionRule::Slug`] when it is not.
    pub fn new(text: &str) -> Result<IconName, SectionError> {
        if is_slug(text) {
            Ok(IconName(text.to_string()))
        } else {
            Err(SectionError::new("icon", SectionRule::Slug))
        }
    }

    /// The name as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for IconName {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<IconName, D::Error> {
        let text = String::deserialize(deserializer)?;
        IconName::new(&text).map_err(serde::de::Error::custom)
    }
}

/// The longest name of a section, in characters.
pub const NAME_MAX: usize = 60;

/// A name in the three languages paapeOS speaks. Every one is required, so
/// no reader sees a section named in a language they did not choose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Names {
    /// English.
    pub en: String,
    /// Spanish.
    pub es: String,
    /// Portuguese.
    pub pt: String,
}

impl Names {
    /// The name in the language whose code is `code` (`en`, `es`, `pt`, or
    /// a tag such as `pt-BR`); English for any other.
    #[must_use]
    pub fn get(&self, code: &str) -> &str {
        match code.get(..2) {
            Some("es") => &self.es,
            Some("pt") => &self.pt,
            _ => &self.en,
        }
    }

    /// The first of the three names that breaks a rule: empty, longer than
    /// `max` characters, or with a control character.
    fn check(&self, field: &str, max: usize) -> Result<(), SectionError> {
        for (code, name) in [("en", &self.en), ("es", &self.es), ("pt", &self.pt)] {
            if let Err(rule) = check_text(name, 1, max) {
                return Err(SectionError::new(&format!("{field}.{code}"), rule));
            }
        }
        Ok(())
    }
}

/// Whether `c` is an invisible character that changes how text around it
/// is shown: the bidirectional marks, embeddings, overrides and isolates
/// (U+061C, U+200E, U+200F, U+202A to U+202E, U+2066 to U+2069), and the
/// zero-width space, word joiner and byte order mark (U+200B, U+2060,
/// U+FEFF). Joiners used by scripts and emoji (U+200C, U+200D) are not.
///
/// # Examples
///
/// ```
/// use paapeos_core::sections::is_hidden_format;
///
/// assert!(is_hidden_format('\u{202E}'));
/// assert!(!is_hidden_format('a') && !is_hidden_format('\u{200D}'));
/// ```
#[must_use]
pub fn is_hidden_format(c: char) -> bool {
    matches!(
        c,
        '\u{061C}'
            | '\u{200B}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

/// Whether `text` has from `min` to `max` characters, none of them a
/// control character or a [hidden format character](is_hidden_format), and
/// is not only blank.
///
/// # Errors
///
/// [`SectionRule::Length`] or [`SectionRule::Control`].
pub fn check_text(text: &str, min: usize, max: usize) -> Result<(), SectionRule> {
    let count = text.chars().count();
    if count < min || count > max || (min > 0 && text.trim().is_empty()) {
        Err(SectionRule::Length { min, max })
    } else if text.chars().any(|c| c.is_control() || is_hidden_format(c)) {
        Err(SectionRule::Control)
    } else {
        Ok(())
    }
}

/// One section of the navigation.
/// A key a configuration file adds that this type does not know is refused
/// by [`Config::from_table`](crate::config::Config::from_table); a client
/// reading the API ignores it, so a newer server's optional key does not
/// break it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SectionDeclaration {
    /// Its id: in addresses (`/sections/{id}`), in the API and in app
    /// manifests (`app.section`).
    pub id: SectionId,
    /// Its name in every language.
    pub names: Names,
    /// Its icon, from the front end's set.
    pub icon: IconName,
    /// Where it goes: sections are listed by `order`, then by id. Built-in
    /// sections take 10, 20, 30... so a declared one can go between them.
    pub order: u32,
    /// The built-in module whose screen it is; `None` for a declared
    /// section, whose screen lists the apps placed in it. A configuration
    /// file may not set it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub module: Option<Module>,
    /// Who sees it (ADR 22): `viewer` when absent, as every built-in
    /// section. A section for the household says `member`; one only
    /// operators should see says `operator`. Who does not see a section
    /// sees none of the apps placed in it.
    #[serde(default)]
    pub audience: Audience,
    /// The personal capability whose data the section shows, above the
    /// apps placed in it, such as `finance` (ADR 25). At most one section
    /// shows each.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shows: Option<Capability>,
    /// Who among its audience may read what it shows, when it shows
    /// something (ADR 25) or is one of the household's shared sections,
    /// `home`, `games` and `projects` (ADR 31, 37); the default depends on what it shows (see
    /// [`SectionDeclaration::readers`]). Never served: the names stay in
    /// the configuration.
    #[serde(default, skip_serializing)]
    #[schemars(skip)]
    pub readers: Option<Readers>,
}

/// The sections the server adds by itself when what they show is configured
/// and no section of that id is declared: the updates of the lab (ADR 34), the
/// projects (ADR 37), the files (ADR 92) and the packages (ADR 91), in this
/// order. Their names are built in.
pub const IMPLICIT: [&str; 4] = ["updates", "projects", "files", "packages"];

/// The household's shared sections (ADR 31): the smart home, the game
/// libraries and the projects (ADR 37). Their readers say who among the
/// household sees them.
pub const SHARED: [&str; 3] = ["home", "games", "projects"];

impl SectionDeclaration {
    /// Whether `caller` sees it; anyone anonymous in open mode reads as a
    /// viewer. A section that shows personal data is seen only by the
    /// readers it admits too (ADR 25).
    #[must_use]
    pub fn shown_to(&self, caller: Option<&Principal>) -> bool {
        self.admits(caller, Reader::Person)
    }

    /// Checks what serde cannot: the names' lengths and characters, and that
    /// the id is not reserved.
    ///
    /// # Errors
    ///
    /// The first [`SectionError`] found.
    pub fn validate(&self) -> Result<(), SectionError> {
        if self.module.is_none() && RESERVED.contains(&self.id.as_str()) {
            return Err(SectionError::new("id", SectionRule::Reserved));
        }
        if let Some(shows) = self.shows {
            if !shows.personal() {
                return Err(SectionError::new("shows", SectionRule::NotPersonal));
            }
        }
        match &self.readers {
            Some(_) if self.shows.is_none() && !SHARED.contains(&self.id.as_str()) => {
                return Err(SectionError::new("readers", SectionRule::NotAllowed));
            }
            Some(readers) => readers.validate()?,
            None => {}
        }
        self.names.check("names", NAME_MAX)
    }

    /// Who among its audience may read it: the declared readers, or the
    /// default of what it shows: nobody for a sensitive capability, every
    /// reader otherwise (as every section that shows nothing personal).
    #[must_use]
    pub fn readers(&self) -> Readers {
        match (&self.readers, self.shows) {
            (Some(readers), _) => readers.clone(),
            (None, Some(shows)) if shows.sensitive() => Readers::nobody(),
            (None, _) => Readers::everyone(),
        }
    }

    /// Whether `who`, reading as `reader`, may see this section: its
    /// audience (ADR 22) admits them, and so do its readers (ADR 25).
    #[must_use]
    pub fn admits(&self, who: Option<&Principal>, reader: Reader) -> bool {
        self.audience.admits(who)
            && self
                .readers()
                .admits(who, reader, self.shows.is_some_and(Capability::sensitive))
    }
}

/// The English, Spanish and Portuguese names of the built-in sections, the
/// same as `nav.<slug>` in `locales/` (a test checks it).
fn builtin_names(module: Module) -> [&'static str; 3] {
    match module {
        Module::Overview => ["Overview", "Resumen", "Visão geral"],
        Module::Apps => ["Apps", "Aplicaciones", "Aplicativos"],
        Module::Media => ["Media", "Multimedia", "Mídia"],
        Module::Code => ["Code", "Código", "Código"],
        Module::Agents => ["Agents", "Agentes", "Agentes"],
        Module::Infra => ["Infrastructure", "Infraestructura", "Infraestrutura"],
        Module::Pool => ["Tasks", "Tareas", "Tarefas"],
        Module::Storage => ["Storage", "Almacenamiento", "Armazenamento"],
        Module::Network => ["Network", "Red", "Rede"],
        Module::Security => ["Security", "Seguridad", "Segurança"],
        Module::Networking => ["Networking", "Conectividad", "Conectividade"],
        Module::Monitoring => ["Monitoring", "Monitoreo", "Monitoramento"],
        Module::Ml => ["Models", "Modelos", "Modelos"],
        Module::Vault => ["Vault", "Bóveda", "Cofre"],
        Module::Services => ["Services", "Servicios", "Serviços"],
    }
}

/// The built-in sections: one per [`Module`], in [`Module::ALL`]'s order,
/// with orders 10, 20, 30...
///
/// # Examples
///
/// ```
/// use paapeos_core::model::Module;
/// use paapeos_core::sections::builtin;
///
/// let sections = builtin();
/// assert_eq!(sections.len(), Module::ALL.len());
/// assert_eq!(sections[1].module, Some(Module::Apps));
/// assert_eq!(sections[1].order, 20);
/// ```
#[must_use]
pub fn builtin() -> Vec<SectionDeclaration> {
    Module::ALL
        .iter()
        .zip(1u32..)
        .map(|(module, place)| {
            let [en, es, pt] = builtin_names(*module);
            SectionDeclaration {
                id: SectionId(module.slug().to_string()),
                names: Names {
                    en: en.to_string(),
                    es: es.to_string(),
                    pt: pt.to_string(),
                },
                icon: IconName(module.slug().to_string()),
                order: place * 10,
                module: Some(*module),
                audience: Audience::Viewer,
                shows: None,
                readers: None,
            }
        })
        .collect()
}

/// What a section broke.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SectionRule {
    /// Not a slug: a lowercase letter, then lowercase letters, digits and
    /// `-`, from 2 to 32 characters.
    Slug,
    /// The id is one the server keeps for itself.
    Reserved,
    /// Another section has the same id.
    Duplicate,
    /// A text is empty, blank or too long.
    Length {
        /// Fewest characters.
        min: usize,
        /// Most characters.
        max: usize,
    },
    /// A text holds a control character.
    Control,
    /// The field may not be set here, such as `module` in `[[sections]]`.
    NotAllowed,
    /// `shows` names a capability that is not personal: it already feeds
    /// a built-in module.
    NotPersonal,
    /// Another section already shows the same capability.
    AlreadyShown,
}

impl fmt::Display for SectionRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SectionRule::Slug => f.write_str(
                "must be a lowercase letter, then lowercase letters, digits and '-', 2 to 32 characters",
            ),
            SectionRule::Reserved => f.write_str("is reserved by paapeOS"),
            SectionRule::Duplicate => f.write_str("is already the id of another section"),
            SectionRule::Length { min, max } => {
                write!(f, "must have from {min} to {max} characters, not only blanks")
            }
            SectionRule::Control => {
                f.write_str("must not contain control or invisible direction characters")
            }
            SectionRule::NotAllowed => f.write_str("may not be set here"),
            SectionRule::NotPersonal => f.write_str(
                "must name a personal capability (finance, ...), not one a built-in module shows",
            ),
            SectionRule::AlreadyShown => f.write_str("is already shown by another section"),
        }
    }
}

/// Why a section was refused: the field and the rule it broke.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("section {field} {rule}")]
pub struct SectionError {
    /// The field, such as `id`, `names.es` or `sections[2].icon`.
    pub field: String,
    /// The rule it broke.
    pub rule: SectionRule,
}

impl SectionError {
    fn new(field: &str, rule: SectionRule) -> SectionError {
        SectionError {
            field: field.to_string(),
            rule,
        }
    }
}

/// Every section of an installation, built-in and declared, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionCatalog {
    sections: Vec<SectionDeclaration>,
    /// Ids left out of the navigation by `[interface]` (ADR 30).
    hidden: Vec<String>,
}

impl Default for SectionCatalog {
    /// The built-in sections only: what a 0.9 installation has.
    fn default() -> SectionCatalog {
        SectionCatalog {
            sections: builtin(),
            hidden: Vec::new(),
        }
    }
}

impl SectionCatalog {
    /// The built-in sections and `declared`, ordered by `order`, then id.
    ///
    /// # Errors
    ///
    /// The first [`SectionError`] of a declared section, its field prefixed
    /// with `sections[<index>]`: a reserved or repeated id (a built-in one
    /// included), or a name that breaks a rule.
    pub fn new(declared: Vec<SectionDeclaration>) -> Result<SectionCatalog, SectionError> {
        let mut sections = builtin();
        for (index, section) in declared.into_iter().enumerate() {
            let at = |error: SectionError| SectionError {
                field: format!("sections[{index}].{}", error.field),
                rule: error.rule,
            };
            if section.module.is_some() {
                return Err(at(SectionError::new("module", SectionRule::NotAllowed)));
            }
            section.validate().map_err(at)?;
            if sections.iter().any(|known| known.id == section.id) {
                return Err(at(SectionError::new("id", SectionRule::Duplicate)));
            }
            if section.shows.is_some() && sections.iter().any(|known| known.shows == section.shows)
            {
                return Err(at(SectionError::new("shows", SectionRule::AlreadyShown)));
            }
            sections.push(section);
        }
        sections.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.id.cmp(&b.id)));
        Ok(SectionCatalog {
            sections,
            hidden: Vec::new(),
        })
    }

    /// Adds the section `id` of [`IMPLICIT`], after every other one, so that
    /// what it shows has a way in from the navigation. It is for viewers. The
    /// files are for members too, as each reads only their own there, and
    /// come after the media. A section
    /// with that id that is already there, such as a declared one, wins; an id
    /// that is not implicit adds nothing.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::sections::SectionCatalog;
    ///
    /// let catalog = SectionCatalog::default().with_implicit("updates");
    /// assert_eq!(catalog.all().last().map(|s| s.id.as_str()), Some("updates"));
    /// ```
    #[must_use]
    pub fn with_implicit(mut self, id: &str) -> SectionCatalog {
        let [en, es, pt] = match id {
            "updates" => ["Updates", "Actualizaciones", "Atualizações"],
            "projects" => ["Projects", "Proyectos", "Projetos"],
            "files" => ["Files", "Archivos", "Arquivos"],
            "packages" => [
                "Packages and images",
                "Paquetes e imágenes",
                "Pacotes e imagens",
            ],
            _ => return self,
        };
        let audience = match id {
            "files" => Audience::Member,
            _ => Audience::Viewer,
        };
        if self.get(id).is_some() {
            return self;
        }
        let last = self.sections.iter().map(|section| section.order).max();
        let media = self
            .sections
            .iter()
            .find(|s| s.module == Some(Module::Media));
        let order = match media {
            Some(media) if id == "files" => media.order.saturating_add(1),
            _ => last.unwrap_or(0).saturating_add(10),
        };
        self.sections.push(SectionDeclaration {
            id: SectionId(id.to_string()),
            names: Names {
                en: en.to_string(),
                es: es.to_string(),
                pt: pt.to_string(),
            },
            icon: IconName(id.to_string()),
            order,
            module: None,
            audience,
            shows: None,
            readers: None,
        });
        self.sections
            .sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.id.cmp(&b.id)));
        self
    }

    /// The same sections laid out as `[interface]` says (ADR 30): each
    /// given order replaces the declared one, and hidden sections are left
    /// out of [`SectionCatalog::shown_to`]. [`SectionCatalog::get`] still
    /// finds a hidden section: its address answers.
    #[must_use]
    pub fn laid_out(mut self, interface: &crate::settings::Interface) -> SectionCatalog {
        for section in &mut self.sections {
            if let Some(order) = interface.order(section.id.as_str()) {
                section.order = order;
            }
        }
        self.sections
            .sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.id.cmp(&b.id)));
        self.hidden = self
            .sections
            .iter()
            .map(|section| section.id.as_str().to_string())
            .filter(|id| interface.hidden(id))
            .collect();
        self
    }

    /// Whether `[interface]` leaves the section `id` out of the navigation.
    #[must_use]
    pub fn is_hidden(&self, id: &str) -> bool {
        self.hidden.iter().any(|hidden| hidden == id)
    }

    /// Every section, in order.
    #[must_use]
    pub fn all(&self) -> &[SectionDeclaration] {
        &self.sections
    }

    /// The section with this id.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&SectionDeclaration> {
        self.sections
            .iter()
            .find(|section| section.id.as_str() == id)
    }

    /// The section that shows `capability`, when one does.
    #[must_use]
    pub fn showing(&self, capability: Capability) -> Option<&SectionDeclaration> {
        self.sections
            .iter()
            .find(|section| section.shows == Some(capability))
    }

    /// The sections `caller` sees, in order (see
    /// [`SectionDeclaration::shown_to`]).
    #[must_use]
    pub fn shown_to(&self, caller: Option<&Principal>) -> Vec<SectionDeclaration> {
        self.sections
            .iter()
            .filter(|section| section.shown_to(caller) && !self.is_hidden(section.id.as_str()))
            .cloned()
            .collect()
    }

    /// The sections that are not a built-in module, in order.
    pub fn declared(&self) -> impl Iterator<Item = &SectionDeclaration> {
        self.sections
            .iter()
            .filter(|section| section.module.is_none())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn declared(toml_text: &str) -> SectionDeclaration {
        toml::from_str(toml_text).unwrap()
    }

    const FINANCE: &str = r#"
        id = "finance"
        icon = "wallet"
        order = 35
        names = { en = "Finance", es = "Finanzas", pt = "Finanças" }
    "#;

    #[test]
    fn builtin_sections_are_the_modules_in_their_order() {
        let sections = builtin();
        let ids: Vec<&str> = sections.iter().map(|s| s.id.as_str()).collect();
        let slugs: Vec<&str> = Module::ALL.iter().map(|m| m.slug()).collect();
        assert_eq!(ids, slugs);
        assert!(sections.iter().all(|s| s.validate().is_ok()));
        assert!(sections.windows(2).all(|w| w[0].order < w[1].order));
    }

    #[test]
    fn an_implicit_section_is_for_viewers_and_a_declared_one_wins() {
        let catalog = SectionCatalog::default()
            .with_implicit("updates")
            .with_implicit("projects")
            .with_implicit("finance");
        let last: Vec<&str> = catalog
            .all()
            .iter()
            .rev()
            .take(2)
            .map(|s| s.id.as_str())
            .collect();
        assert_eq!(last, ["projects", "updates"]);
        assert_eq!(catalog.all().len(), builtin().len() + 2);
        let updates = catalog.get("updates").unwrap();
        let person = |role| Principal {
            name: "ana".into(),
            role,
        };
        assert!(updates.shown_to(Some(&person(crate::model::Role::Viewer))));
        assert!(!updates.shown_to(Some(&person(crate::model::Role::Member))));
        let mine = "id = \"updates\"\nicon = \"updates\"\norder = 15\naudience = \"operator\"\nnames = { en = \"Mine\", es = \"Mia\", pt = \"Minha\" }";
        let catalog = SectionCatalog::new(vec![declared(mine)])
            .unwrap()
            .with_implicit("updates");
        assert_eq!(catalog.get("updates").unwrap().names.en, "Mine");
        assert_eq!(catalog.all().len(), builtin().len() + 1);
    }

    #[test]
    fn the_files_are_added_for_members_after_the_media() {
        let catalog = SectionCatalog::default().with_implicit("files");
        let ids: Vec<&str> = catalog.all().iter().map(|s| s.id.as_str()).collect();
        let media = ids.iter().position(|id| *id == "media").unwrap();
        assert_eq!(ids[media + 1], "files");
        assert_eq!(catalog.get("files").unwrap().audience, Audience::Member);
    }

    #[test]
    fn builtin_names_match_the_translations() {
        let i18n = crate::presentation::i18n::I18n::load().unwrap();
        use crate::presentation::i18n::{Lang, TextKey};
        for section in builtin() {
            let module = section.module.unwrap();
            for lang in Lang::ALL {
                assert_eq!(
                    section.names.get(lang.code()),
                    i18n.t(lang, module.text_key()),
                    "{} in {}",
                    module.slug(),
                    lang.code()
                );
            }
        }
    }

    #[test]
    fn a_declared_section_goes_in_its_order() {
        let catalog = SectionCatalog::new(vec![declared(FINANCE)]).unwrap();
        let ids: Vec<&str> = catalog.all().iter().map(|s| s.id.as_str()).collect();
        let at = ids.iter().position(|id| *id == "finance").unwrap();
        assert_eq!(ids[at - 1], "media");
        assert_eq!(ids[at + 1], "code");
        assert_eq!(catalog.declared().count(), 1);
        assert_eq!(
            catalog.get("finance").unwrap().names.get("es-MX"),
            "Finanzas"
        );
        assert_eq!(catalog.get("finance").unwrap().names.get("de"), "Finance");
    }

    #[test]
    fn the_default_catalog_is_the_builtin_one() {
        assert_eq!(
            SectionCatalog::default(),
            SectionCatalog::new(vec![]).unwrap()
        );
    }

    #[test]
    fn refusals_name_the_field() {
        let cases = [
            (
                FINANCE.replace("finance", "media"),
                "sections[0].id",
                SectionRule::Duplicate,
            ),
            (
                FINANCE.replace("\"finance\"", "\"api\""),
                "sections[0].id",
                SectionRule::Reserved,
            ),
            (
                FINANCE.replace("Finanzas", ""),
                "sections[0].names.es",
                SectionRule::Length {
                    min: 1,
                    max: NAME_MAX,
                },
            ),
            (
                FINANCE.replace("Finanzas", "Fin\\u0007"),
                "sections[0].names.es",
                SectionRule::Control,
            ),
        ];
        for (text, field, rule) in cases {
            let error = SectionCatalog::new(vec![declared(&text)]).unwrap_err();
            assert_eq!(
                (error.field.as_str(), &error.rule),
                (field, &rule),
                "{text}"
            );
            assert!(error.to_string().starts_with(&format!("section {field} ")));
        }
        let twice = SectionCatalog::new(vec![declared(FINANCE), declared(FINANCE)]).unwrap_err();
        assert_eq!(twice.field, "sections[1].id");
    }

    #[test]
    fn hostile_ids_and_icons_do_not_parse() {
        for bad in [
            "Finance",
            "../x",
            "a",
            "fin ance",
            "-x",
            "x-",
            "finança",
            &"a".repeat(33),
        ] {
            let text = FINANCE.replace("\"finance\"", &format!("{bad:?}"));
            assert!(
                toml::from_str::<SectionDeclaration>(&text).is_err(),
                "{bad}"
            );
            let text = FINANCE.replace("\"wallet\"", &format!("{bad:?}"));
            assert!(
                toml::from_str::<SectionDeclaration>(&text).is_err(),
                "icon {bad}"
            );
        }
        let with_module = format!("{FINANCE}\nmodule = \"media\"\n");
        let error = SectionCatalog::new(vec![declared(&with_module)]).unwrap_err();
        assert_eq!(
            (error.field.as_str(), error.rule),
            ("sections[0].module", SectionRule::NotAllowed)
        );
        let missing_pt = FINANCE.replace(", pt = \"Finanças\"", "");
        assert!(toml::from_str::<SectionDeclaration>(&missing_pt).is_err());
    }

    #[test]
    fn it_serializes_without_a_module_when_declared() {
        let json = serde_json::to_value(declared(FINANCE)).unwrap();
        assert!(json.get("module").is_none());
        let json = serde_json::to_value(&builtin()[0]).unwrap();
        assert_eq!(json["module"], "overview");
    }

    #[test]
    fn a_section_shows_a_personal_capability_once() {
        let money = format!("{FINANCE}\nshows = \"finance\"\n");
        let catalog = SectionCatalog::new(vec![declared(&money)]).unwrap();
        assert_eq!(
            catalog.showing(Capability::Finance).map(|s| s.id.as_str()),
            Some("finance")
        );
        let other = money.replacen("id = \"finance\"", "id = \"money\"", 1);
        let error = SectionCatalog::new(vec![declared(&money), declared(&other)]).unwrap_err();
        assert_eq!(
            (error.field.as_str(), error.rule),
            ("sections[1].shows", SectionRule::AlreadyShown)
        );
        let media = format!("{FINANCE}\nshows = \"media\"\n");
        let error = SectionCatalog::new(vec![declared(&media)]).unwrap_err();
        assert_eq!(
            (error.field.as_str(), error.rule),
            ("sections[0].shows", SectionRule::NotPersonal)
        );
        let unknown = format!("{FINANCE}\nshows = \"crystal_ball\"\n");
        assert!(SectionCatalog::new(vec![declared(&unknown)]).is_err());
    }

    #[test]
    fn a_sensitive_section_admits_nobody_until_the_owner_names_who() {
        use crate::model::{Principal, Role};
        use crate::personal::readers::Reader;
        let operator = Principal {
            name: "alice".into(),
            role: Role::Operator,
        };
        let money = declared(&format!("{FINANCE}\nshows = \"finance\"\n"));
        assert!(!money.admits(Some(&operator), Reader::Person,));
        let named = declared(&format!(
            "{FINANCE}\nshows = \"finance\"\n[readers]\npeople = [\"alice\"]\n"
        ));
        assert!(named.admits(Some(&operator), Reader::Person));
        assert!(!named.admits(Some(&operator), Reader::Agent));
        assert!(!named.admits(None, Reader::Person));
        // A section that shows nothing personal is what it was before.
        let plain = declared(FINANCE);
        assert!(plain.admits(None, Reader::Person));
        let error = SectionCatalog::new(vec![declared(&format!(
            "{FINANCE}\n[readers]\npeople = [\"alice\"]\n"
        ))])
        .unwrap_err();
        assert_eq!(
            (error.field.as_str(), error.rule),
            ("sections[0].readers", SectionRule::NotAllowed)
        );
        let machine = declared(&format!(
            "{FINANCE}\nshows = \"finance\"\n[readers]\nroles = [\"machine\"]\n"
        ));
        let error = SectionCatalog::new(vec![machine]).unwrap_err();
        assert_eq!(error.field, "sections[0].readers.roles[0]");
    }

    #[test]
    fn the_readers_are_never_served() {
        let named = declared(&format!(
            "{FINANCE}\nshows = \"finance\"\n[readers]\npeople = [\"alice\"]\n"
        ));
        let json = serde_json::to_value(&named).unwrap();
        assert_eq!(json["shows"], "finance");
        assert!(json.get("readers").is_none());
        assert!(!json.to_string().contains("alice"));
    }
}
