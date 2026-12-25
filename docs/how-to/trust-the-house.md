# Trust the server's certificate

Goal: every device of the local network opens its pages over `https`
without a warning, and the authority they trust is not valid for any
other site. The decision is [ADR 33](../adr/0033-certificates-and-reach.md).

## 1. Choose who issues

| You have | Use | Devices |
|---|---|---|
| A public domain (say `example.org`), even if the services are only on the local network | **Public certificates through ACME with a DNS challenge**: the certificate controller proves it controls `home.example.org` with a DNS record, so nothing on the local network is reachable from outside | Nothing to install. The names appear in public certificate transparency logs. |
| No public domain, or names that exist only on the local network | **An internal authority**, limited to the local names with name constraints | Trust it once on each device (step 4). |

paapeOS reads either through an adapter, and without a cluster it can
obtain the public certificate itself. It never holds the private key of the
local authority.

## 2. Tell paapeOS the local names and who issues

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

### Without a cluster, let paapeOS obtain it

With a public domain and a DNS server that takes changes, paapeOS is the
ACME client ([ADR 55](../adr/0055-certificates-and-proxies-outside-a-cluster.md)).
It puts the key and the chain in files; a reverse proxy serves them.

1. Make a directory for the files, which only the server's user can enter:

   ```sh
   sudo install -d -o paapeos -g paapeos -m 0700 /srv/certificates
   ```

   In a container, mount it at the same path, writable. The image runs as a
   user without rights and its own files cannot be written, so without the
   mount nothing is kept. The directory holds private keys: include that in
   how you protect its backups.

2. Add the certificate. This one writes the record with a signed DNS UPDATE;
   [the reference](../reference/adapters.md#acme) has the other ways.

   ```toml
   [[services]]
   id = "house"
   adapter = "acme"
   token_file = "/etc/paapeos/tsig-secret"
   [services.options]
   names = ["home.example.org", "*.home.example.org"]
   agree_terms = true              # you read the authority's terms of service
   state_dir = "/srv/certificates"
   resolver = "192.0.2.53"         # a DNS server that answers for the public zone
   dns = "rfc2136"
   server = "192.0.2.53"
   zone = "example.org"
   key_name = "paapeos"
   ```

3. Look at Settings, Certificates. Within a minute or two it shows the
   certificate, or why there is none. Correct what it says and choose
   **Renew now**: otherwise it waits an hour or more after a failure.

4. This first certificate is a test: it comes from Let's Encrypt's staging
   directory and no device trusts it. When it works, add
   `directory = "https://acme-v02.api.letsencrypt.org/directory"` for the
   real one. It replaces the test at the next try, or with **Renew now**.

5. Point the proxy at `/srv/certificates/house/fullchain.pem` and
   `/srv/certificates/house/privkey.pem`. They have mode 0600, so the proxy
   has to read them as root, as most do when they start, or as the same user.

**The proxy has to be told of a renewal.** paapeOS runs no command, so it
does not reload anything. How each picks the new files up:

| Proxy | The files | After a renewal |
|---|---|---|
| nginx | `ssl_certificate`, `ssl_certificate_key` | `nginx -s reload` |
| Caddy | `tls fullchain.pem privkey.pem` in the site | `caddy reload --force`: without `--force` a configuration that did not change is not loaded again |
| Traefik | `tls.certificates` in a file of the file provider | It watches that file, not the certificates: change the file (`touch` it) |
| HAProxy | `crt-store` with `crt` and `key` (3.0 and later) | Reload the service |

A certificate is renewed with a third of its life ahead, so a timer that
reloads the proxy once a day is enough. Settings, Certificates shows what
each address really serves: the old certificate there means the proxy was
not reloaded.

**paapeOS itself serves plain HTTP.** This certificate does not change
that: put paapeOS behind the same proxy, as any other service.

## 3. Limit the authority to the local names

A device that trusts an authority accepts any certificate it issues, for
`bank.example.net` too, unless the authority's own certificate carries
**name constraints**. paapeOS reads them and says *limited to the local
names*, *none*, *wider than the local names* or *not critical*.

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
*Limited to the local names*. The tests in
`crates/paapeos-providers/src/exposure/tests.rs` check with `rustls` that
a leaf the old authority issued is accepted by a client that trusts the
new one, and that the new one is refused for any other name.

## 4. Trust it on each device

Open the server's address on the device with **`http://`**, and not
`https://`: the page there comes before the browser's own warning. It needs
the reverse proxy to pass `http` on to paapeOS with `X-Forwarded-Proto: http`,
instead of redirecting by itself.

1. **Certificate not recognised**: choose **Download the certificate**, or on
   an iPhone or iPad **Download the profile**. A device that knows the
   certificate already goes straight on to the server.
2. **Install the certificate**: follow the steps. Android shows a warning of its
   own; the page has a picture of it, with the button to press.
3. **Check the certificate**: compare the SHA-256 fingerprint in the device's
   own settings with the one that a signed-in device shows in Settings,
   Certificates. **They match** opens the server. **They differ** says how to
   remove the certificate: do not use it.

The page prints no fingerprint: whoever could change the file on the way could
print the true one beside it. When this is the first device, read the
server's with `paapeos trust status` on a computer that you trust.

The same steps are at `https://<server>/trust`, for a signed-in device, with
the other systems and the fingerprint:

- **iPhone, iPad, Mac**: download the profile, install it in Settings,
  then (iPhone and iPad) turn on full trust in General, About,
  Certificate Trust Settings.
- **Android**: download the certificate, then in Settings search for CA
  certificate and tap Install. Some
  apps trust only their own list and will still warn.
- **Windows**: open the certificate, Install Certificate, Local Machine,
  Trusted Root Certification Authorities; or
  `paapeos trust install --url https://paapeos.homelab.example` in a
  terminal run as administrator.
- **Linux**: `sudo paapeos trust install --url https://paapeos.homelab.example`
  (`sudo` does not read your configuration file, so it is told the address;
  `--dry-run` only says what it would do). Firefox keeps its own list: turn on
  `security.enterprise_roots.enabled` or import it there.

### Sign the profile for iPhone, iPad and Mac

The profile is served unsigned unless you name a certificate to sign it:

```toml
[exposure]
profile_certificate = "/etc/paapeos/profile/fullchain.pem"   # the certificate, then its chain
profile_key = "/etc/paapeos/profile/privkey.pem"             # its key, which only the server's user can read
```

What a device shows depends on who issued that certificate:

- **A public authority** the device already trusts: this is what lets it
  show the profile as verified. The files of the
  [`acme` adapter](#without-a-cluster-let-paapeos-obtain-it) work, but not
  while they come from the staging directory, which no device trusts.
- **The local authority**: the device cannot show it as verified
  before it trusts that authority, which is what this profile is for. If you
  do it, use a certificate the authority issued: its own is refused.

RSA keys and ECDSA keys (P-256, P-384) are both taken. **Prefer RSA**: we
found no source that confirms iOS accepts a profile signed with ECDSA. The
`acme` adapter makes ECDSA keys, so an RSA one comes from another client.

The signed profile is kept for an hour, or until its certificate ends, and the
files are read again to sign the next one, so a renewed certificate needs no
restart. When the profile cannot be signed (the certificate ended, the key is another
one's), it is served unsigned and Settings, Certificates says why. The page
`/trust` says whether it is signed, and by whom.

A signature says who made the profile. It does not replace the comparison
below: whoever can hand a device another certificate can hand it another
profile too.

### Compare the fingerprint

**Compare the fingerprint before you install.** The device fetched the
certificate over a connection it cannot check yet, so someone on the path
could have handed it another one. The page over `https` shows the SHA-256
fingerprint as text and as a QR code; compare it with the one a device you already
trust shows (its Certificates page, the device approval page when you
approve this device's sign-in, or `paapeos trust status`).
`paapeos trust install` needs no trust beforehand: it asks the server without
checking who answers and without sending your credential, shows the
fingerprint, and installs nothing until you say that it is the same, or give it
with `--fingerprint`. Your signed-in session confirms it only when its own
connection could be checked without this authority; otherwise the program says
that only you can.

**The `paapeos` command, the desktop client and the machine agent do not read
the system's store.** They trust the public authorities and the one in their
own configuration:

- `paapeos login` at a server it does not know shows the fingerprint, asks the
  same question and remembers the authority. So does `paapeos trust install`
  when the configuration file already names the server.
- The desktop client asks the same on its first page.
- `paapeos-agent join` takes the downloaded file with `--ca paapeos-ca.crt`.

`paapeos trust` remembers what it installed (in your data directory);
`paapeos trust remove` takes out exactly those, showing each fingerprint
first, and never one it did not install. Over plain `http` a signed-in
session confirms nothing: compare the fingerprint yourself. To take one
out by hand, remove the profile or the certificate in the system's
settings.
