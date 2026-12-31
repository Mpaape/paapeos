//! Which service a request is answered from (ADR 49).
//!
//! After `identify` has said who asks, and before any route is chosen, the
//! request goes to the routes over the whole service, or to the same routes
//! over the view of what the caller may reach ([`Service::viewed`]). A
//! handler cannot tell which, and has nothing to filter.
//!
//! [`Service::viewed`]: paapeos_app::Service::viewed

use crate::auth::Caller;
use crate::controllers::apps::AppSecret;
use crate::{routes_over, AppState, Shared};
use axum::extract::Request;
use axum::response::{IntoResponse, Response};
use axum::Router;
use paapeos_app::access::Visible;
use paapeos_core::access::Subject;
use paapeos_core::model::Module;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

/// The routes over the whole service, and over each view asked for so far.
///
/// It lives as long as one `AppState`: settings saved live make another one
/// (ADR 30), so no view outlives the rules it was built from. There is at
/// most one view for each different answer of the rules.
pub(crate) struct Views {
    state: Shared,
    whole: Router,
    cut: Mutex<HashMap<Visible, (Shared, Router)>>,
}

/// Who `request` comes from, for the rules; `None` when it only reaches
/// what is public, or a machine's own routes.
fn subject<'a>(request: &'a Request, caller: &'a Caller) -> Option<Subject<'a>> {
    if request.extensions().get::<AppSecret>().is_some() {
        // An app acts for nobody here: what a rule names is not its to read.
        return Some(Subject::nobody());
    }
    caller.subject()
}

impl Views {
    pub(crate) fn new(state: Shared) -> Views {
        Views {
            whole: routes_over(state.clone()),
            state,
            cut: Mutex::default(),
        }
    }

    /// The state and the routes for who sent `request`.
    fn chosen(&self, request: &Request) -> (Shared, Router) {
        let visible = request
            .extensions()
            .get::<Caller>()
            .and_then(|caller| subject(request, caller))
            .map(|subject| self.state.service.visible_to(&subject))
            .filter(|visible| !visible.is_whole());
        let Some(visible) = visible else {
            return (self.state.clone(), self.whole.clone());
        };
        let caller = request.extensions().get::<Caller>();
        let who = caller.and_then(|caller| caller.principal.as_ref());
        let reads_security = who.is_some() && self.state.service.shows(Module::Security, who);
        let mut cut = self
            .cut
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(known) = cut.get(&visible) {
            return known.clone();
        }
        let whole = &self.state;
        let service = whole.service.viewed(&visible);
        let state: Shared = Arc::new(AppState {
            config: service.viewed_config(&whole.config),
            service: Arc::new(service),
            adapters: whole.adapters.clone(),
            server: whole.server.clone(),
            auth: whole.auth.clone(),
            i18n: whole.i18n.clone(),
            sections: whole.sections.clone(),
            version: whole.version,
        });
        if reads_security {
            // A view begins with nothing read, and this reading takes seconds:
            // it is made behind the first page, not in front of its own place.
            // One that settings replaced before it began reads nothing.
            let service = Arc::downgrade(&state.service);
            tokio::spawn(async move {
                if let Some(service) = service.upgrade() {
                    service.security().await;
                }
            });
        }
        let view = (state.clone(), routes_over(state));
        cut.insert(visible, view.clone());
        view
    }

    pub(crate) async fn answer(&self, request: Request) -> Response {
        let (_, routes) = self.chosen(&request);
        routes.oneshot(request).await.into_response()
    }

    /// The state `request` is answered from.
    #[cfg(test)]
    pub(crate) fn state_for(&self, request: &Request) -> Shared {
        self.chosen(request).0
    }
}
