# paapeos-provenance

Proves that a release's `SHA256SUMS` was signed by the release workflow of
its repository when the tag was pushed (ADR 43): the Sigstore bundle is
checked offline, against the trust root compiled in.

It reads nothing over the network. `paapeos-providers` reads the files and
serves the install scripts from what this crate accepts; the agent can link
the same check without linking the adapters.
