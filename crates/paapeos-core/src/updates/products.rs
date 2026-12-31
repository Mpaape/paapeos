//! Products: the items one installation updates together, counted and shown
//! as one decision. A source says so through a Helm release or chart, a
//! common label of the workload, else the namespace and registry owner; an
//! item alone is a product of its own.

use super::view::ItemStatus;
use super::{ImageRef, Installed, ItemKind};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A label of a workload that names the product it belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProductLabel {
    /// The label's key, such as `app.kubernetes.io/part-of`.
    pub key: String,
    /// Its value.
    pub value: String,
}

/// What a source knows of the product an item belongs to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProductHint {
    /// The Helm release name, when the workload belongs to one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<String>,
    /// The Helm chart name, without its version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chart: Option<String>,
    /// A label shared by the product's workloads, when there is no Helm one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<ProductLabel>,
}

/// The name of a Helm chart in its `helm.sh/chart` label, without its version.
///
/// # Examples
///
/// ```
/// use paapeos_core::updates::products::chart_name;
///
/// assert_eq!(chart_name("longhorn-1.6.2"), "longhorn");
/// assert_eq!(chart_name("cert-manager-v1.12.0"), "cert-manager");
/// assert_eq!(chart_name("longhorn"), "longhorn");
/// ```
#[must_use]
pub fn chart_name(label: &str) -> &str {
    let label = label.trim();
    let is_version = |text: &str| {
        let rest = text.strip_prefix('v').unwrap_or(text);
        let first = rest.chars().take_while(|c| c.is_ascii_digit()).count();
        first > 0
            && rest[first..].starts_with('.')
            && rest
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'))
    };
    for (at, _) in label.match_indices('-') {
        let name = &label[..at];
        if !name.is_empty() && is_version(&label[at + 1..]) {
            return name;
        }
    }
    label
}

/// One product: its items and, when the source named it, its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Product<'a> {
    /// The identity its items share.
    pub key: String,
    /// Its name from its source; `None` when the source did not name it.
    pub name: Option<String>,
    /// Its items, in the order they were given.
    pub items: Vec<&'a ItemStatus>,
}

impl<'a> Product<'a> {
    /// What a person calls the product: its name from the source, its scope
    /// when it has several anonymous items, else the name `single` gives one.
    #[must_use]
    pub fn title_or(&self, single: impl FnOnce(&'a ItemStatus) -> String) -> String {
        if let Some(name) = &self.name {
            name.clone()
        } else if self.items.len() > 1 {
            self.items[0].installed.item.scope.clone()
        } else {
            single(self.items[0])
        }
    }
}

fn nonempty(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|text| !text.is_empty())
}

fn owner_of(image: &ImageRef) -> String {
    match image.repository.split_once('/') {
        Some((owner, _)) => format!("{}/{owner}", image.registry),
        None => image.registry.clone(),
    }
}

fn identity(status: &ItemStatus) -> (String, Option<String>) {
    let item = &status.installed.item;
    if item.kind != ItemKind::Image {
        return (format!("item:{}", item), None);
    }
    let base = format!("{}:{}/{}", item.kind.as_str(), item.source, item.scope);
    if let Some(hint) = &status.installed.product {
        if let Some(release) = nonempty(hint.release.as_deref()) {
            return (
                format!("{base}/release:{release}"),
                Some(release.to_string()),
            );
        }
        if let Some(chart) = nonempty(hint.chart.as_deref()).map(chart_name) {
            return (format!("{base}/chart:{chart}"), Some(chart.to_string()));
        }
        if let Some(label) = &hint.label {
            let key = label.key.trim();
            let value = label.value.trim();
            if !key.is_empty() && !value.is_empty() {
                return (
                    format!("{base}/label:{key}={value}"),
                    Some(value.to_string()),
                );
            }
        }
    }
    if let Installed::Image { image, .. } = &status.installed.installed {
        return (format!("{base}/registry:{}", owner_of(image)), None);
    }
    (format!("item:{}", item), None)
}

/// The products of `items`, in the order their first item was given.
#[must_use]
pub fn products<'a, I>(items: I) -> Vec<Product<'a>>
where
    I: IntoIterator<Item = &'a ItemStatus>,
{
    let mut products: Vec<Product<'a>> = Vec::new();
    for status in items {
        let (key, name) = identity(status);
        match products.iter_mut().find(|product| product.key == key) {
            Some(product) => product.items.push(status),
            None => products.push(Product {
                key,
                name,
                items: vec![status],
            }),
        }
    }
    products
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updates::index::Fit;
    use crate::updates::policy::{Decision, ItemPrefs, When, Why};
    use crate::updates::{Coverage, InstalledItem, ItemRef, Traits};

    fn image(scope: &str, name: &str, part: &str, image: &str) -> ItemStatus {
        ItemStatus {
            installed: InstalledItem {
                item: ItemRef::new(ItemKind::Image, "cluster", scope, name, Some(part.into())),
                installed: Installed::Image {
                    image: image.parse().unwrap(),
                    running: None,
                },
                traits: Traits::default(),
                health: None,
                product: None,
            },
            candidate: None,
            fit: Fit::Fits,
            advisories: Vec::new(),
            fixes: Vec::new(),
            coverage: Coverage::NotChecked,
            newer_error: None,
            decision: Decision {
                when: When::UpToDate,
                why: Why::UpToDate,
                urgent: false,
            },
            next: None,
            appliable: true,
            managed: false,
            prefs: ItemPrefs::default(),
        }
    }

    fn with(mut status: ItemStatus, hint: ProductHint) -> ItemStatus {
        status.installed.product = Some(hint);
        status
    }

    fn release(name: &str) -> ProductHint {
        ProductHint {
            release: Some(name.into()),
            ..ProductHint::default()
        }
    }

    #[test]
    fn a_release_is_one_product_whatever_its_parts_are() {
        let items = [
            with(
                image(
                    "longhorn-system",
                    "longhorn-manager",
                    "longhorn-manager",
                    "ghcr.io/longhornio/longhorn-manager:1.7.2",
                ),
                release("longhorn"),
            ),
            with(
                image(
                    "longhorn-system",
                    "longhorn-ui",
                    "longhorn-ui",
                    "ghcr.io/longhornio/longhorn-ui:1.7.1",
                ),
                release("longhorn"),
            ),
            with(
                image(
                    "other",
                    "longhorn-ui",
                    "longhorn-ui",
                    "ghcr.io/longhornio/longhorn-ui:1.7.1",
                ),
                release("longhorn"),
            ),
            with(
                image(
                    "longhorn-system",
                    "backup",
                    "backup",
                    "ghcr.io/longhornio/longhorn-backup:1.7.2",
                ),
                release("other"),
            ),
        ];
        let products = products(items.iter());
        assert_eq!(products.len(), 3);
        assert_eq!(products[0].items.len(), 2);
        assert_eq!(products[0].name.as_deref(), Some("longhorn"));
        assert_eq!(products[0].items[0].installed.item.name, "longhorn-manager");
        assert_eq!(products[1].name.as_deref(), Some("longhorn"));
        assert_eq!(products[2].name.as_deref(), Some("other"));
    }

    #[test]
    fn a_chart_groups_when_there_is_no_release_and_loses_its_version() {
        assert_eq!(chart_name("cert-manager-v1.12.0"), "cert-manager");
        assert_eq!(
            chart_name("kube-prometheus-stack-55.0.0"),
            "kube-prometheus-stack"
        );
        assert_eq!(chart_name("longhorn-1.6.2-rc1"), "longhorn");
        assert_eq!(chart_name("my-2app-1.0.0"), "my-2app");
        assert_eq!(chart_name("longhorn"), "longhorn");
        let items = [
            with(
                image(
                    "cert-manager",
                    "cert-manager",
                    "controller",
                    "quay.io/jetstack/cert-manager-controller:v1.12.0",
                ),
                ProductHint {
                    chart: Some("cert-manager-v1.12.0".into()),
                    ..ProductHint::default()
                },
            ),
            with(
                image(
                    "cert-manager",
                    "cert-manager-webhook",
                    "webhook",
                    "quay.io/jetstack/cert-manager-webhook:v1.12.0",
                ),
                ProductHint {
                    chart: Some("cert-manager-v1.12.0".into()),
                    ..ProductHint::default()
                },
            ),
        ];
        let products = products(items.iter());
        assert_eq!(products.len(), 1);
        assert_eq!(products[0].items.len(), 2);
        assert_eq!(products[0].name.as_deref(), Some("cert-manager"));
    }

    #[test]
    fn a_common_label_groups_when_there_is_no_helm_metadata() {
        let hint = || ProductHint {
            label: Some(ProductLabel {
                key: "app.kubernetes.io/part-of".into(),
                value: "grafana".into(),
            }),
            ..ProductHint::default()
        };
        let items = [
            with(
                image(
                    "monitoring",
                    "grafana",
                    "grafana",
                    "docker.io/grafana/grafana:11.0.0",
                ),
                hint(),
            ),
            with(
                image(
                    "monitoring",
                    "grafana-sidecar",
                    "sidecar",
                    "docker.io/kiwigrid/k8s-sidecar:1.27.0",
                ),
                hint(),
            ),
        ];
        let products = products(items.iter());
        assert_eq!(products.len(), 1);
        assert_eq!(products[0].name.as_deref(), Some("grafana"));
        assert_eq!(products[0].items.len(), 2);
    }

    #[test]
    fn release_wins_over_chart_and_label() {
        let first = with(
            image("web", "site", "app", "example.org/lab/site:1"),
            ProductHint {
                release: Some("site".into()),
                chart: Some("other-chart".into()),
                label: Some(ProductLabel {
                    key: "app".into(),
                    value: "other".into(),
                }),
            },
        );
        let second = with(
            image("web", "worker", "app", "example.org/lab/worker:1"),
            ProductHint {
                release: Some("site".into()),
                chart: Some("another-chart".into()),
                label: None,
            },
        );
        let products = products([&first, &second]);
        assert_eq!(products.len(), 1);
        assert_eq!(products[0].name.as_deref(), Some("site"));
    }

    #[test]
    fn the_namespace_and_registry_owner_group_what_has_no_other_mark() {
        let same = [
            image(
                "storage",
                "manager",
                "manager",
                "ghcr.io/longhornio/longhorn-manager:1.7.2",
            ),
            image(
                "storage",
                "ui",
                "ui",
                "ghcr.io/longhornio/longhorn-ui:1.7.2",
            ),
        ];
        let other_owner = image("storage", "helper", "helper", "docker.io/library/busybox:1");
        let other_namespace = image(
            "another",
            "manager",
            "manager",
            "ghcr.io/longhornio/longhorn-manager:1.7.2",
        );
        let items = [
            same[0].clone(),
            same[1].clone(),
            other_owner,
            other_namespace,
        ];
        let products = products(items.iter());
        assert_eq!(products.len(), 3);
        assert_eq!(products[0].items.len(), 2);
        assert_eq!(products[0].name, None);
        assert_eq!(products[0].title_or(|_| "single".into()), "storage");
        assert_eq!(products[1].items.len(), 1);
        assert_eq!(products[2].items.len(), 1);
    }

    #[test]
    fn a_repository_without_an_owner_uses_its_registry() {
        let items = [
            image("edge", "proxy", "app", "example.org/proxy:1"),
            image("edge", "hook", "app", "example.org/hook:1"),
        ];
        let products = products(items.iter());
        assert_eq!(products.len(), 1);
        assert_eq!(products[0].items.len(), 2);
    }

    #[test]
    fn an_item_alone_is_its_own_product() {
        let mut app = image("apps", "notes", "notes", "example.org/lab/notes:1");
        app.installed.item = ItemRef::new(ItemKind::App, "apps", "home", "notes", None);
        let mut other = app.clone();
        other.installed.item = ItemRef::new(ItemKind::App, "apps", "home", "other", None);
        let items = [
            image("edge", "site", "app", "example.org/lab/site:1"),
            app,
            other,
        ];
        let products = products(items.iter());
        assert_eq!(products.len(), 3);
        assert!(products.iter().all(|product| product.items.len() == 1));
    }
}
