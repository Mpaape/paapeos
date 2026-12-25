//! The lines a reverse proxy needs to ask this server before it lets a
//! request through (ADR 85): one place, read by the settings page, shown by
//! the guide and run by the live tests of `.github/live/reach`, so that what
//! is shown is what was tried.

/// Where a proxy asks, written as each proxy wants it.
const MARKS: [&str; 3] = ["{{ask}}", "{{upstream}}", "{{path}}"];

/// Each file of lines, with the name it is shown under.
const FILES: [(&str, &str); 5] = [
    ("Traefik (file)", include_str!("traefik.toml")),
    (
        "Traefik (Kubernetes)",
        include_str!("traefik-kubernetes.yaml"),
    ),
    ("Caddy", include_str!("caddy.caddyfile")),
    ("nginx (server)", include_str!("nginx-server.conf")),
    ("nginx (location)", include_str!("nginx-location.conf")),
];

/// The lines of every proxy, for a proxy that reaches this server's forward
/// authentication at `ask`, such as
/// `http://paapeos.internal.example:8080/forward-auth`.
#[must_use]
pub fn proxy_lines(ask: &str) -> Vec<(&'static str, String)> {
    let start = ask.find("://").map_or(0, |at| at + 3);
    let at = ask[start..].find('/').map_or(ask.len(), |at| start + at);
    let (upstream, path) = ask.split_at(at);
    let values = [ask, upstream, path];
    FILES
        .iter()
        .map(|(name, text)| {
            let mut text = text.replace("\r\n", "\n");
            for (mark, value) in MARKS.iter().zip(values) {
                text = text.replace(mark, value);
            }
            (*name, text)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_file_is_filled_with_where_the_proxy_asks() {
        let lines = proxy_lines("http://paapeos.internal.example:8080/forward-auth");
        for (name, text) in &lines {
            assert!(!text.contains("{{"), "{name}: {text}");
        }
        let of = |name: &str| &lines.iter().find(|(n, _)| *n == name).unwrap().1;
        for name in ["Traefik (file)", "Traefik (Kubernetes)"] {
            let text = of(name);
            assert!(
                text.contains("\"http://paapeos.internal.example:8080/forward-auth\""),
                "{text}"
            );
        }
        let caddy = of("Caddy");
        assert!(
            caddy.contains("forward_auth http://paapeos.internal.example:8080 {"),
            "{caddy}"
        );
        assert!(caddy.contains("uri /forward-auth\n"), "{caddy}");
        let nginx = of("nginx (server)");
        assert!(
            nginx.contains(
                "proxy_pass http://paapeos.internal.example:8080/forward-auth?style=status;"
            ),
            "{nginx}"
        );
        assert!(
            nginx.contains("proxy_pass http://paapeos.internal.example:8080;"),
            "{nginx}"
        );
    }

    /// Traefik reads one set of keys from a file and from a `Middleware`;
    /// only the file is run by a live test.
    #[test]
    fn the_cluster_lines_ask_as_those_of_the_file_do() {
        let lines = proxy_lines("http://paapeos.internal.example:8080/forward-auth");
        let (file, cluster) = (&lines[0].1, &lines[1].1);
        let quoted = |text: &str| -> Vec<String> {
            text.lines()
                .filter(|line| !line.trim_start().starts_with('#'))
                .filter_map(|line| {
                    line.split_once(" = \"\"")
                        .map(|(key, _)| key.replace('"', ""))
                })
                .collect()
        };
        for header in quoted(file) {
            assert!(
                cluster.contains(&format!("      {header}: \"\"\n")),
                "{header}"
            );
        }
        assert_eq!(quoted(file).len(), 12);
        for part in [
            "trustForwardHeader",
            "authRequestHeaders",
            "authResponseHeaders",
            "Sec-WebSocket-Key",
            "paapeos-sign-in",
        ] {
            assert!(file.contains(part) && cluster.contains(part), "{part}");
        }
    }
}
