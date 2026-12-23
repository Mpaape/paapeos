//! What went wrong, as the television says it (ADR 60): the kind and the code
//! of a request that gave nothing to show, the sentences, the actions, the
//! wait before each new try, the places visited and the report a person may
//! send.
//!
//! The kinds, the codes and the cleaning of a report are
//! [`paapeos_core::failure`]'s. The sentences are those of the server's
//! locales, and are written here too because the server may be the thing
//! that is gone.

use paapeos_core::failure::{code, Client, FailureKind, Remedy, Report, STEPS_MAX};
use paapeos_core::presentation::i18n::Lang;

/// What the network half knows of a request that gave nothing to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// No answer the application may read.
    NoAnswer,
    /// The server answered with a status that is not a success.
    Status(u16),
    /// An answer this build cannot read.
    Unreadable,
}

impl Outcome {
    /// The kind of failure it is.
    #[must_use]
    pub fn kind(self) -> FailureKind {
        match self {
            Outcome::NoAnswer => FailureKind::Unreachable,
            Outcome::Status(status) => FailureKind::from_status(status),
            Outcome::Unreadable => FailureKind::Unreadable,
        }
    }

    /// The short code a person can quote, such as `T-NET-000`.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_tv::failure::Outcome;
    ///
    /// assert_eq!(Outcome::NoAnswer.code(), "T-NET-000");
    /// assert_eq!(Outcome::Status(502).code(), "T-SVC-502");
    /// ```
    #[must_use]
    pub fn code(self) -> String {
        let status = match self {
            Outcome::Status(status) => Some(status),
            Outcome::NoAnswer | Outcome::Unreadable => None,
        };
        code(Client::Tv, self.kind(), status)
    }
}

/// The language of a page from its `lang` attribute; English when it names
/// none that paapeOS speaks.
#[must_use]
pub fn lang(tag: &str) -> Lang {
    Lang::parse(tag).unwrap_or(Lang::En)
}

/// The words around a failure that are not about its kind.
#[derive(Debug, PartialEq, Eq)]
pub struct Words {
    /// Ask again.
    pub retry: &'static str,
    /// Return to where the person was.
    pub back: &'static str,
    /// Sign in again.
    pub sign_in: &'static str,
    /// Look at the state of the services.
    pub status: &'static str,
    /// What the machine said.
    pub details: &'static str,
    /// Look at the report.
    pub report: &'static str,
    /// Send the report.
    pub send: &'static str,
    /// Throw away a report kept from before.
    pub discard: &'static str,
    /// The line with the code, with `{code}` and `{time}`.
    pub code_line: &'static str,
    /// The report is on its way.
    pub sending: &'static str,
    /// The server took the report.
    pub sent: &'static str,
    /// The server has nowhere to take reports.
    pub not_taken: &'static str,
    /// The report could not be sent and is kept.
    pub not_sent: &'static str,
    /// The title over what would be sent.
    pub preview: &'static str,
    /// The title over a report kept from before.
    pub waiting: &'static str,
    /// The names of the report's lines: application, system, place, code,
    /// time and steps.
    pub lines: [&'static str; 6],
    /// The service behind the media pages, the requests, the games and any
    /// other place, to put where a sentence says `{service}`.
    services: [&'static str; 4],
}

const EN: Words = Words {
    retry: "Try again",
    back: "Back",
    sign_in: "Sign in",
    status: "State of the service",
    details: "Details",
    report: "Report",
    send: "Send",
    discard: "Do not send",
    code_line: "Code {code}, at {time}.",
    sending: "Sending…",
    sent: "Sent to your server.",
    not_taken: "This server does not take reports yet.",
    not_sent: "It was not sent. The report is kept for the next time the application starts.",
    preview: "What will be sent",
    waiting: "A report is waiting to be sent",
    lines: ["Application", "System", "Place", "Code", "Time", "Steps"],
    services: [
        "the media server",
        "the request service",
        "the game library",
        "a service",
    ],
};

const ES: Words = Words {
    retry: "Intentar de nuevo",
    back: "Volver",
    sign_in: "Iniciar sesión",
    status: "Estado del servicio",
    details: "Detalles",
    report: "Informar",
    send: "Enviar",
    discard: "No enviar",
    code_line: "Código {code}, a las {time}.",
    sending: "Enviando…",
    sent: "Enviado a tu servidor.",
    not_taken: "Este servidor todavía no recibe informes.",
    not_sent: "No se envió. El informe se guarda para la próxima vez que se abra la aplicación.",
    preview: "Lo que se enviará",
    waiting: "Hay un informe por enviar",
    lines: ["Aplicación", "Sistema", "Lugar", "Código", "Hora", "Pasos"],
    services: [
        "el servidor multimedia",
        "el servicio de pedidos",
        "la biblioteca de juegos",
        "un servicio",
    ],
};

const PT: Words = Words {
    retry: "Tentar de novo",
    back: "Voltar",
    sign_in: "Entrar",
    status: "Estado do serviço",
    details: "Detalhes",
    report: "Relatar",
    send: "Enviar",
    discard: "Não enviar",
    code_line: "Código {code}, às {time}.",
    sending: "Enviando…",
    sent: "Enviado ao seu servidor.",
    not_taken: "Este servidor ainda não recebe relatos.",
    not_sent: "Não foi enviado. O relato fica guardado para a próxima vez que o aplicativo abrir.",
    preview: "O que será enviado",
    waiting: "Há um relato para enviar",
    lines: ["Aplicativo", "Sistema", "Lugar", "Código", "Hora", "Passos"],
    services: [
        "o servidor de mídia",
        "o serviço de pedidos",
        "a biblioteca de jogos",
        "um serviço",
    ],
};

/// The words of a language.
#[must_use]
pub fn words(lang: Lang) -> &'static Words {
    match lang {
        Lang::Es => &ES,
        Lang::Pt => &PT,
        _ => &EN,
    }
}

/// The title and the sentence of a kind; a `{service}` is still in them.
fn sentences(lang: Lang, kind: FailureKind) -> (&'static str, &'static str) {
    use FailureKind::{Inside, Missing, Refused, Service, SignIn, Slow, Unreachable, Unreadable};
    match lang {
        Lang::Es => match kind {
            Unreachable => (
                "El servidor no responde.",
                "Puede estar apagado o reiniciándose, o este dispositivo puede estar sin red. \
                 Se vuelve a intentar solo.",
            ),
            Slow => (
                "Esto tarda más de lo que debería.",
                "El servidor puede estar ocupado. Se vuelve a intentar solo.",
            ),
            SignIn => (
                "Este dispositivo tiene que iniciar sesión de nuevo.",
                "Tu sesión terminó. Inicia sesión y podrás seguir desde aquí.",
            ),
            Refused => (
                "No tienes permiso para abrir esto.",
                "Quien cuida de paapeOS puede darte acceso.",
            ),
            Missing => (
                "Esto ya no está aquí.",
                "Puede que se haya movido o eliminado.",
            ),
            Service => (
                "{service} no responde a paapeOS.",
                "paapeOS funciona, pero {service} puede haberse detenido o estar \
                 reiniciándose. Se vuelve a intentar solo.",
            ),
            Unreadable => (
                "paapeOS respondió algo que esta aplicación no entiende.",
                "Puede que uno de los dos necesite una actualización.",
            ),
            Inside => (
                "Algo falló dentro de paapeOS.",
                "No es por algo que hayas hecho. Inténtalo de nuevo en un momento.",
            ),
        },
        Lang::Pt => match kind {
            Unreachable => (
                "O servidor não está respondendo.",
                "Ele pode estar desligado ou reiniciando, ou este aparelho pode estar sem \
                 rede. Tentando de novo sozinho.",
            ),
            Slow => (
                "Isto está demorando mais do que deveria.",
                "O servidor pode estar ocupado. Tentando de novo sozinho.",
            ),
            SignIn => (
                "Este aparelho precisa entrar de novo.",
                "Sua sessão terminou. Entre e você pode continuar daqui.",
            ),
            Refused => (
                "Você não tem permissão para abrir isto.",
                "Quem cuida do paapeOS pode dar acesso a você.",
            ),
            Missing => (
                "Isto não está mais aqui.",
                "Pode ter sido movido ou removido.",
            ),
            Service => (
                "{service} não está respondendo ao paapeOS.",
                "O paapeOS está funcionando, mas {service} pode ter parado ou estar \
                 reiniciando. Tentando de novo sozinho.",
            ),
            Unreadable => (
                "O paapeOS respondeu algo que este aplicativo não entende.",
                "Um dos dois pode precisar de uma atualização.",
            ),
            Inside => (
                "Algo deu errado dentro do paapeOS.",
                "Não foi algo que você fez. Tente de novo em um instante.",
            ),
        },
        _ => match kind {
            Unreachable => (
                "The server is not answering.",
                "It may be turned off or restarting, or this device may be off the network. \
                 Trying again by itself.",
            ),
            Slow => (
                "This is taking longer than it should.",
                "The server may be busy. Trying again by itself.",
            ),
            SignIn => (
                "This device has to sign in again.",
                "Your session ended. Sign in and you can go on from here.",
            ),
            Refused => (
                "You are not allowed to open this.",
                "Whoever looks after paapeOS can give you access.",
            ),
            Missing => (
                "This is not here any more.",
                "It may have been moved or removed.",
            ),
            Service => (
                "{service} is not answering paapeOS.",
                "paapeOS is working, but {service} may be stopped or restarting. \
                 Trying again by itself.",
            ),
            Unreadable => (
                "paapeOS answered something this application does not understand.",
                "One of the two may need an update.",
            ),
            Inside => (
                "Something went wrong inside paapeOS.",
                "It is not something you did. Try again in a moment.",
            ),
        },
    }
}

/// The text with its first letter a capital.
fn capital(text: String) -> String {
    let mut letters = text.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => text,
    }
}

/// The title and the one sentence of a failure of `kind` in the place called
/// `place` (one of [`PLACES`]).
#[must_use]
pub fn says(lang: Lang, kind: FailureKind, place: &str) -> (String, String) {
    let service = words(lang).services[match place {
        "home" | "library" | "title" | "details" | "film" => 0,
        "requests" | "search" => 1,
        "games" => 2,
        _ => 3,
    }];
    let (title, sentence) = sentences(lang, kind);
    (
        capital(title.replace("{service}", service)),
        sentence.replace("{service}", service),
    )
}

/// Something that can be chosen on the screen of a failure and on the ones it
/// opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Ask again.
    Retry,
    /// Return to where the person was.
    Back,
    /// Sign in again.
    SignIn,
    /// Look at the state of the services.
    Status,
    /// Look at the report.
    Report,
    /// What the machine said.
    Details,
    /// Send the report.
    Send,
    /// Throw away a report kept from before.
    Discard,
}

impl Action {
    /// What its tile says.
    #[must_use]
    pub fn label(self, words: &Words) -> &'static str {
        match self {
            Action::Retry => words.retry,
            Action::Back => words.back,
            Action::SignIn => words.sign_in,
            Action::Status => words.status,
            Action::Report => words.report,
            Action::Details => words.details,
            Action::Send => words.send,
            Action::Discard => words.discard,
        }
    }
}

/// The tiles of the screen of a failure, the first of them in focus: what can
/// be done about the kind, then the report and the details. `can_back` says
/// whether there is a place behind, `can_status` whether the account may open
/// the server's overview. A tile that would do nothing is not offered.
#[must_use]
pub fn actions(kind: FailureKind, can_back: bool, can_status: bool) -> Vec<Action> {
    let mut actions: Vec<Action> = kind
        .remedies()
        .iter()
        .filter_map(|remedy| match remedy {
            Remedy::Retry => Some(Action::Retry),
            Remedy::Back => can_back.then_some(Action::Back),
            Remedy::SignIn => Some(Action::SignIn),
            Remedy::Status => can_status.then_some(Action::Status),
        })
        .collect();
    // With nowhere to go back to, asking again is all there is left.
    if actions.is_empty() {
        actions.push(Action::Retry);
    }
    actions.extend([Action::Report, Action::Details]);
    actions
}

/// The seconds to wait before the next try, after `tries` of them.
#[must_use]
pub fn wait_secs(tries: u32) -> u32 {
    match tries {
        0 => 5,
        1 => 10,
        _ => 30,
    }
}

/// The names of the places of the application, as a report says them: never
/// what was in them.
pub const PLACES: [&str; 12] = [
    "home",
    "title",
    "requests",
    "games",
    "search",
    "sign_in",
    "library",
    "details",
    "film",
    "screen",
    "more",
    "diagnosis",
];

/// The last places visited, the oldest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Steps(Vec<&'static str>);

impl Steps {
    /// Remembers a place. Anything that is not the name of one is ignored,
    /// and a place asked for again is one step.
    pub fn visit(&mut self, place: &str) {
        let Some(known) = PLACES.iter().find(|known| **known == place) else {
            return;
        };
        if self.0.last() == Some(known) {
            return;
        }
        self.0.push(known);
        if self.0.len() > STEPS_MAX {
            self.0.remove(0);
        }
    }

    /// The places, as a report carries them.
    #[must_use]
    pub fn list(&self) -> Vec<String> {
        self.0.iter().map(|place| (*place).to_owned()).collect()
    }
}

/// The report of a failure, cleaned: what is shown is what is sent.
#[must_use]
pub fn report(
    version: &str,
    system: &str,
    place: &str,
    code: &str,
    at: &str,
    steps: &Steps,
) -> Report {
    Report {
        client: Client::Tv,
        version: version.to_owned(),
        system: system.to_owned(),
        place: place.to_owned(),
        code: code.to_owned(),
        at: at.to_owned(),
        steps: steps.list(),
        note: None,
        ended: None,
    }
    .cleaned()
}

/// Everything a report holds, line by line.
#[must_use]
pub fn lines(words: &Words, report: &Report) -> Vec<String> {
    let values = [
        format!("paapeOS TV {}", report.version),
        report.system.clone(),
        report.place.clone(),
        report.code.clone(),
        report.at.clone(),
        report.steps.join(", "),
    ];
    words
        .lines
        .iter()
        .zip(values)
        .map(|(name, value)| format!("{name}: {value}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::presentation::i18n::I18n;

    #[test]
    fn each_outcome_has_its_kind_and_code() {
        for (outcome, kind, code) in [
            (Outcome::NoAnswer, FailureKind::Unreachable, "T-NET-000"),
            (Outcome::Unreadable, FailureKind::Unreadable, "T-ANS-000"),
            (Outcome::Status(401), FailureKind::SignIn, "T-SIG-401"),
            (Outcome::Status(403), FailureKind::Refused, "T-REF-403"),
            (Outcome::Status(404), FailureKind::Missing, "T-MIS-404"),
            (Outcome::Status(500), FailureKind::Inside, "T-APP-500"),
            (Outcome::Status(502), FailureKind::Service, "T-SVC-502"),
            (Outcome::Status(504), FailureKind::Slow, "T-SLO-504"),
            (Outcome::Status(429), FailureKind::Unreadable, "T-ANS-429"),
        ] {
            assert_eq!(outcome.kind(), kind, "{outcome:?}");
            assert_eq!(outcome.code(), code, "{outcome:?}");
        }
    }

    #[test]
    fn the_language_is_the_page_s_and_english_otherwise() {
        assert_eq!(lang("pt-BR"), Lang::Pt);
        assert_eq!(lang("es-419"), Lang::Es);
        assert_eq!(lang("en"), Lang::En);
        assert_eq!(lang("de"), Lang::En);
        assert_eq!(lang(""), Lang::En);
    }

    /// The sentences are those of the server's locales; only a kind that
    /// recovers says how it is tried again.
    #[test]
    fn every_kind_and_action_is_said_in_three_languages() {
        let i18n = I18n::load().unwrap();
        let trying = [
            (Lang::En, "Trying again by itself."),
            (Lang::Es, "Se vuelve a intentar solo."),
            (Lang::Pt, "Tentando de novo sozinho."),
        ];
        for (lang, trying) in trying {
            for kind in FailureKind::ALL {
                let (title, sentence) = sentences(lang, kind);
                let key = |part: &str| format!("failure.{}.{part}", kind.slug());
                assert_eq!(title, i18n.t(lang, &key("title")), "{lang:?}");
                if kind.recovers() {
                    assert!(sentence.ends_with(trying), "{lang:?}: {sentence}");
                } else {
                    assert_eq!(sentence, i18n.t(lang, &key("text")), "{lang:?}");
                }
                let (title, sentence) = says(lang, kind, "home");
                assert!(!title.is_empty() && !sentence.is_empty());
                assert!(!title.contains('{') && !sentence.contains('{'));
            }
            let words = words(lang);
            for (action, key) in [
                (Action::Retry, "retry"),
                (Action::Back, "back"),
                (Action::SignIn, "sign_in"),
                (Action::Status, "status"),
                (Action::Details, "details"),
                (Action::Report, "report"),
                (Action::Send, "send"),
            ] {
                let key = format!("failure.do.{key}");
                assert_eq!(action.label(words), i18n.t(lang, &key), "{lang:?}");
            }
            for text in [
                words.discard,
                words.code_line,
                words.sending,
                words.sent,
                words.not_taken,
                words.not_sent,
                words.preview,
                words.waiting,
            ]
            .into_iter()
            .chain(words.lines)
            .chain(words.services)
            {
                assert!(!text.is_empty(), "{lang:?}");
            }
            assert!(words.code_line.contains("{code}") && words.code_line.contains("{time}"));
        }
        for kind in FailureKind::ALL {
            let titles = Lang::ALL.map(|lang| says(lang, kind, "home").0);
            assert!(
                titles[0] != titles[1] && titles[0] != titles[2] && titles[1] != titles[2],
                "{titles:?}"
            );
        }
    }

    #[test]
    fn a_service_is_named_by_the_place() {
        let title = |place| says(Lang::En, FailureKind::Service, place).0;
        assert_eq!(title("home"), "The media server is not answering paapeOS.");
        assert_eq!(
            title("search"),
            "The request service is not answering paapeOS."
        );
        assert_eq!(title("games"), "The game library is not answering paapeOS.");
        assert_eq!(title("screen"), "A service is not answering paapeOS.");
    }

    #[test]
    fn what_is_in_front_is_something_that_does_something() {
        use Action::{Back, Details, Report, Retry, SignIn, Status};
        assert_eq!(
            actions(FailureKind::Unreachable, false, false),
            [Retry, Report, Details]
        );
        assert_eq!(
            actions(FailureKind::Unreachable, true, false),
            [Retry, Back, Report, Details]
        );
        assert_eq!(
            actions(FailureKind::SignIn, true, false),
            [SignIn, Back, Report, Details]
        );
        assert_eq!(
            actions(FailureKind::Service, true, true),
            [Status, Retry, Back, Report, Details]
        );
        assert_eq!(
            actions(FailureKind::Missing, false, false),
            [Retry, Report, Details]
        );
        for kind in FailureKind::ALL {
            let actions = actions(kind, true, true);
            assert_eq!(actions.last(), Some(&Details));
            assert_eq!(actions[actions.len() - 2], Report);
        }
    }

    #[test]
    fn the_waits_grow_and_stay() {
        assert_eq!([0, 1, 2, 3, 900].map(wait_secs), [5, 10, 30, 30, 30]);
    }

    #[test]
    fn the_steps_hold_the_last_places_and_nothing_else() {
        let mut steps = Steps::default();
        for not in ["A Great Film", "title-4821", "sign-in", "report", ""] {
            steps.visit(not);
        }
        assert_eq!(steps.list(), Vec::<String>::new());
        steps.visit("home");
        steps.visit("home");
        steps.visit("title");
        assert_eq!(steps.list(), ["home", "title"]);
        for _ in 0..8 {
            steps.visit("search");
            steps.visit("home");
        }
        assert_eq!(steps.list().len(), STEPS_MAX);
        assert_eq!(steps.list().last().map(String::as_str), Some("home"));
    }

    #[test]
    fn the_report_is_clean_and_shown_whole() {
        let mut steps = Steps::default();
        steps.visit("home");
        steps.visit("search");
        let report = report(
            "0.14.0",
            "Tizen 8.0",
            "search",
            "T-NET-000",
            "2026-01-31T20:15:00.123Z",
            &steps,
        );
        assert_eq!(report.clone().cleaned(), report);
        assert_eq!(
            lines(words(Lang::En), &report),
            [
                "Application: paapeOS TV 0.14.0",
                "System: Tizen 8.0",
                "Place: search",
                "Code: T-NET-000",
                "Time: 2026-01-31T20:15:00.123Z",
                "Steps: home, search",
            ]
        );
        let json = serde_json::to_value(&report).unwrap();
        let mut keys: Vec<_> = json.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(
            keys,
            ["at", "client", "code", "place", "steps", "system", "version"]
        );
        let dirty = super::report(
            "0.14.0",
            "Tizen at 192.0.2.7",
            "A Great Film",
            "T-NET-000",
            "2026-01-31T20:15:00Z",
            &steps,
        );
        assert_eq!(dirty.system, "Tizen at [removed]");
        assert_eq!(dirty.place, "[removed]");
    }
}
