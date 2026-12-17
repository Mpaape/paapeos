# Trust the house: certificates without warnings

Goal: every device in the house opens the house's pages over `https`
without a warning, and the authority they trust cannot speak for any
other site. The decision is [ADR 33](../adr/0033-certificates-and-reach.md).

## 1. Choose who issues

| You have | Use | Devices |
|---|---|---|
| A public domain (say `example.org`), even if the services are only in the house | **Public certificates through ACME with a DNS challenge**: the certificate controller proves it controls `home.example.org` with a DNS record, so nothing in the house is reachable from outside | Nothing to install. The names appear in public certificate transparency logs. |
| No public domain, or names that exist only in the house | **An internal authority**, limited to the house's names with name constraints | Trust it once on each device (step 4). |

paapeOS reads either through an adapter; it never holds the authority's
private key.

## 2. Tell paapeOS the house's names and who issues

```toml
[exposure]
house_domains = ["home.example.org"]
house_networks = ["192.0.2.0/24"]

# cert-manager in a cluster: its issuers and certificates. The authority's
# public certificate comes from a ConfigMap (a trust bundle) or a file,
# never from a Secret.
[[services]]
id = "certificates"
adapter = "cert-manager"
[services.options]
authority_config_map = "cert-manager/house-bundle/ca.crt"
# or: authority_file = "/etc/paapeos/house-ca.pem"
```

Without a cluster, keep the authority as files:

```toml
[[services]]
id = "house-ca"
adapter = "certificate-files"
[services.options]
authority_file = "/etc/paapeos/house-ca.pem"   # the certificate only
issued_dir = "/etc/paapeos/issued"              # optional: public certificates
```

A file that holds a private key is refused, and its content is dropped.
The cluster role needs `list` on `certificates`, `issuers` and
`clusterissuers` of `cert-manager.io`, and `get` on the one ConfigMap
you name (see `deploy/kubernetes/paapeos.yaml`, the `paapeos-trust-bundle` role).

Settings, Certificates now shows the issuers, the authority with its
fingerprint and name constraints, what was issued and when it ends, and
what each `https` address really serves.

## 3. Limit the authority to the house

A device that trusts an authority accepts any certificate it issues, for
`bank.example.net` too, unless the authority's own certificate carries
**name constraints**. paapeOS reads them and says *limited to the house*,
*none*, *wider than the house* or *not critical*.

To add them without breaking anything, reissue the authority **with the
same key and the same subject**: everything it already issued still
chains to it, and devices that trust the old one keep working until they
install the new one. With OpenSSL, from the directory that holds the key
(which never leaves that machine):

```sh
cat > constraints.cnf <<'EOF'
[ca]
basicConstraints = critical, CA:true
keyUsage = critical, keyCertSign, cRLSign
nameConstraints = critical, permitted;DNS:home.example.org, permitted;IP:192.0.2.0/255.255.255.0, excluded;IP:0:0:0:0:0:0:0:0/0:0:0:0:0:0:0:0
EOF
openssl x509 -in house-ca.pem -signkey house-ca.key -days 3650 \
  -extfile constraints.cnf -extensions ca -out house-ca-constrained.pem
```

Put the new certificate where paapeOS and the issuer read it (the trust
bundle, or `authority_file`). The Certificates page should then say
*Limited to the house*. The tests in
`crates/paapeos-providers/src/exposure/tests.rs` check with `rustls` that
a leaf the old authority issued is accepted by a client that trusts the
new one, and that the new one is refused for a name outside the house.

## 4. Trust it on each device

Open `/trust` on the device (Settings, Certificates, Trust this device).
It shows the one right step for that system first:

- **iPhone, iPad, Mac**: download the profile, install it in Settings,
  then (iPhone and iPad) turn on full trust in General, About,
  Certificate Trust Settings.
- **Android**: download the certificate, then Settings, Security,
  Encryption and credentials, Install a certificate, CA certificate. Some
  apps trust only their own list and will still warn.
- **Windows**: open the certificate, Install Certificate, Local Machine,
  Trusted Root Certification Authorities; or `paapeos trust install` in a
  terminal run as administrator.
- **Linux**: `paapeos trust install --dry-run`, then
  `sudo paapeos trust install`. Firefox keeps its own list: turn on
  `security.enterprise_roots.enabled` or import it there.

**Compare the fingerprint before you install.** The device fetched the
certificate over a connection it cannot check yet, so someone on the path
could have handed it another one. The page shows the SHA-256 fingerprint
as text and as a QR code; compare it with the one a device you already
trust shows (its Certificates page, the device approval page when you
approve this device's sign-in, or `paapeos trust status`).
`paapeos trust install` refuses by itself when the fingerprint differs
from the one your signed-in session gives, and asks you to confirm it.

`paapeos trust` remembers what it installed (in your data directory);
`paapeos trust remove` takes out exactly those, showing each fingerprint
first, and never one it did not install. Over plain `http` a signed-in
session confirms nothing: compare the fingerprint yourself. To take one
out by hand, remove the profile or the certificate in the system's
settings.
