//! Applying a reach (ADR 33): shown first, applied through an adapter,
//! checked after, and undone by itself when what had to keep working stops
//! answering.

use super::reach::{Reach, Route};
use super::{House, Network};
use crate::ports::ProviderResult;
use crate::presentation::i18n::{I18n, Lang};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

/// One object the change writes, as it is and as it would be.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    /// What it is, such as `NetworkPolicy media/paapeos-reach-player` or
    /// `File paapeos-reach-player.toml`.
    pub object: String,
    /// The object as it is now (JSON, or a file's text), or `None` when it
    /// does not exist.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    /// The object as it would be (JSON, or a file's text), or `None` when it
    /// would be removed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

/// Why a reach cannot be applied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "refusal", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Refusal {
    /// The proxy in front sees a node's address, not the client's: an
    /// address allow-list would let everyone in, or lock everyone out.
    ClientAddressNotPreserved {
        /// The route.
        route: String,
    },
    /// Whether the proxy sees the client's address is not known.
    ClientAddressNotKnown {
        /// The route.
        route: String,
    },
    /// The house's networks are not declared.
    NoHouseNetworks,
    /// The VPN's networks are not declared.
    NoVpnNetworks,
    /// The enforcer cannot find what runs the service.
    NotFound,
    /// Applying is off (`[exposure] apply = false`).
    Off,
    /// The proxy in front is not one whose allow-list paapeOS can write, or
    /// the source that reported it cannot apply a reach.
    ProxyNotSupported {
        /// The route.
        route: String,
    },
    /// Routes of several sources lead to the service: a change to one proxy
    /// would leave the others as they are.
    SeveralSources {
        /// The ids of the sources.
        sources: Vec<String>,
    },
    /// The reach asked for is wider than the one declared: declare it first.
    WiderThanDeclared {
        /// The declared reach.
        declared: Reach,
    },
    /// An allow-list or a network policy is there that paapeOS did not
    /// write: it is never changed or removed.
    NotOurs {
        /// The object.
        object: String,
    },
    /// An ingress leads to several services, or a service is behind
    /// several ingresses: a change for one would change the others.
    Shared {
        /// The object.
        object: String,
    },
    /// The service's pods use the machine's network: a network policy
    /// does not apply to them.
    HostNetwork {
        /// The pod.
        pod: String,
    },
    /// What leads to the service could not be read, so nothing is known
    /// about the client's address.
    RoutesNotKnown,
    /// paapeOS's own address is not known (`[server] public_url`), so it
    /// cannot check afterwards that it still answers.
    NoOwnAddress,
    /// The declarations could not be read.
    DeclarationsNotKnown,
}

impl Refusal {
    /// Its name in the API, for programs.
    #[must_use]
    pub fn slug(&self) -> &'static str {
        match self {
            Refusal::ClientAddressNotPreserved { .. } => "client_address_not_preserved",
            Refusal::ClientAddressNotKnown { .. } => "client_address_not_known",
            Refusal::NoHouseNetworks => "no_house_networks",
            Refusal::NoVpnNetworks => "no_vpn_networks",
            Refusal::NotFound => "not_found",
            Refusal::Off => "off",
            Refusal::ProxyNotSupported { .. } => "proxy_not_supported",
            Refusal::SeveralSources { .. } => "several_sources",
            Refusal::WiderThanDeclared { .. } => "wider_than_declared",
            Refusal::NotOurs { .. } => "not_ours",
            Refusal::Shared { .. } => "shared",
            Refusal::HostNetwork { .. } => "host_network",
            Refusal::RoutesNotKnown => "routes_not_known",
            Refusal::NoOwnAddress => "no_own_address",
            Refusal::DeclarationsNotKnown => "declarations_not_known",
        }
    }

    /// Why, and what to do next, in a sentence of `locales/`
    /// (`security.refusal.<slug>`) with the names it carries: the same words
    /// in every front end. A program reads [`Refusal::slug`] instead.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::exposure::enforce::Refusal;
    /// use paapeos_core::presentation::i18n::{I18n, Lang};
    ///
    /// let texts = I18n::load().unwrap();
    /// let refusal = Refusal::NotOurs { object: "Ingress media/player".into() };
    /// assert!(refusal
    ///     .sentence(&texts, Lang::Es)
    ///     .starts_with("Ingress media/player ya tiene una regla"));
    /// ```
    #[must_use]
    pub fn sentence(&self, texts: &I18n, lang: Lang) -> String {
        let key = format!("security.refusal.{}", self.slug());
        let text = texts.t(lang, &key);
        let (name, value) = match self {
            Refusal::ClientAddressNotPreserved { route }
            | Refusal::ClientAddressNotKnown { route }
            | Refusal::ProxyNotSupported { route } => ("{route}", route.clone()),
            Refusal::SeveralSources { sources } => ("{sources}", sources.join(", ")),
            Refusal::WiderThanDeclared { declared } => (
                "{declared}",
                texts
                    .t(lang, &format!("security.reach.{}", declared.slug()))
                    .to_string(),
            ),
            Refusal::NotOurs { object } | Refusal::Shared { object } => {
                ("{object}", object.clone())
            }
            Refusal::HostNetwork { pod } => ("{pod}", pod.clone()),
            Refusal::NoHouseNetworks
            | Refusal::NoVpnNetworks
            | Refusal::NotFound
            | Refusal::Off
            | Refusal::RoutesNotKnown
            | Refusal::NoOwnAddress
            | Refusal::DeclarationsNotKnown => return text.to_string(),
        };
        text.replace(name, &value)
    }
}

/// What applying a reach to one service needs to know.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    /// The service's id.
    pub service: String,
    /// Its address, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The reach to apply.
    pub reach: Reach,
    /// The house's names and networks.
    pub house: House,
    /// The VPN's networks, let in for `vpn`.
    #[serde(default)]
    pub vpn: Vec<Network>,
    /// The routes that lead to it, as observed.
    #[serde(default)]
    pub routes: Vec<Route>,
    /// More namespaces the owner lets in besides the ingress controller's
    /// (`[exposure] allow_namespaces`: metrics, a tunnel's connector).
    #[serde(default)]
    pub namespaces: Vec<String>,
}

impl Target {
    /// The networks this reach lets in: the house's, and the VPN's for
    /// `vpn`; empty (everyone) for `internet`.
    #[must_use]
    pub fn allowed(&self) -> Vec<Network> {
        match self.reach {
            Reach::House => self.house.networks.clone(),
            Reach::Vpn => self
                .house
                .networks
                .iter()
                .chain(self.vpn.iter())
                .copied()
                .collect(),
            Reach::Internet => Vec::new(),
        }
    }
}

/// Refuses an address allow-list in front of a proxy that does not see the
/// client's own address: the first route whose client address is not
/// preserved, or not known. Pure, so every enforcer refuses alike.
///
/// # Examples
///
/// ```
/// use paapeos_core::exposure::enforce::{allow_list_refusal, Refusal};
/// use paapeos_core::exposure::reach::{Route, RouteKind};
///
/// let route = Route {
///     source: "cluster".into(), kind: RouteKind::Proxy, name: "media/player".into(),
///     hosts: vec!["player.home.example.org".into()], service: None, addresses: vec![], backends: vec![],
///     public: None, sign_in: None, allow_list: vec![], client_address: Some(false),
///     asks: vec![], sign_in_by: None, tls: None, may_take: vec![],
///     partial: false,
/// };
/// assert_eq!(
///     allow_list_refusal(&[route]),
///     Some(Refusal::ClientAddressNotPreserved { route: "media/player".into() }),
/// );
/// assert_eq!(allow_list_refusal(&[]), Some(Refusal::RoutesNotKnown));
/// ```
#[must_use]
pub fn allow_list_refusal(routes: &[Route]) -> Option<Refusal> {
    if routes.is_empty() {
        return Some(Refusal::RoutesNotKnown);
    }
    routes.iter().find_map(|route| match route.client_address {
        Some(true) => None,
        Some(false) => Some(Refusal::ClientAddressNotPreserved {
            route: route.name.clone(),
        }),
        None => Some(Refusal::ClientAddressNotKnown {
            route: route.name.clone(),
        }),
    })
}

/// The exact change, before it is made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    /// The service.
    pub service: String,
    /// The reach it applies.
    pub reach: Reach,
    /// The objects it writes; empty when nothing would change.
    #[serde(default)]
    pub changes: Vec<Change>,
    /// Why it cannot be applied, when it cannot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal: Option<Refusal>,
    /// Who loses access when it is applied: namespaces and networks no
    /// longer let in, in words.
    #[serde(default)]
    pub cut_off: Vec<String>,
    /// Whether the change lasts only until the proxy loads its own
    /// configuration file again, which knows nothing of it: the service is
    /// then open as before, and the comparison shows it.
    #[serde(default)]
    pub until_reload: bool,
}

/// Applies a reach to what runs a service. Each call writes only what its
/// plan shows; [`ReachEnforcer::undo`] puts every object back as the plan
/// found it.
#[async_trait]
pub trait ReachEnforcer: Send + Sync {
    /// The change that would apply `target`, without making it.
    async fn plan(&self, target: &Target) -> ProviderResult<Plan>;
    /// Makes the change `plan` shows.
    async fn apply(&self, plan: &Plan) -> ProviderResult<()>;
    /// Puts every object of `plan` back as it was (`before`).
    async fn undo(&self, plan: &Plan) -> ProviderResult<()>;
}

/// Asks to apply a reach to one service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ApplyRequest {
    /// The service's id.
    pub service: String,
    /// The reach to apply; the declared one when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reach: Option<Reach>,
    /// `true` once the person saw the change and agreed; without it the
    /// answer is the change, and nothing is written.
    #[serde(default)]
    pub confirm: bool,
}

/// What became of an apply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
#[non_exhaustive]
pub enum ApplyOutcome {
    /// Shown, not written: send it again with `confirm`.
    Planned,
    /// Nothing would change.
    Nothing,
    /// Refused before anything was written.
    Refused {
        /// Why.
        refusal: Refusal,
    },
    /// Written, and everything that had to keep working answers.
    Applied,
    /// Written, then put back because something stopped answering.
    Undone {
        /// The address that stopped answering.
        check: String,
        /// Whether putting it back worked.
        restored: bool,
    },
    /// Writing failed; what was written was put back.
    Failed {
        /// The error.
        detail: String,
    },
}

/// The answer to an [`ApplyRequest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplyAnswer {
    /// The change.
    pub plan: Plan,
    /// What became of it.
    #[serde(flatten)]
    pub outcome: ApplyOutcome,
    /// The addresses checked after writing.
    #[serde(default)]
    pub checked: Vec<String>,
}
