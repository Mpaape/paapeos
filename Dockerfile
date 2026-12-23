# The binary is built by CI (static, musl) and copied in: the image is the
# binary plus CA certificates, nothing else. The base is pinned by digest
# (the multi-architecture index of the `nonroot` tag); Dependabot proposes
# new digests.

# The directory of the server's state. The image has no shell to make it,
# and a named volume mounted on a directory takes its owner only when the
# image has that directory.
FROM scratch AS state
WORKDIR /var/lib/paapeos

FROM gcr.io/distroless/static-debian12:nonroot@sha256:afa5c872c891853ca7fcf1f12c3edb23f7eeef36189728842dd51042ff57f7ab
ARG TARGETARCH
COPY dist/paaped-${TARGETARCH} /usr/local/bin/paaped
COPY --from=state --chown=nonroot:nonroot /var/lib/paapeos /var/lib/paapeos
EXPOSE 8080
USER nonroot:nonroot
ENTRYPOINT ["/usr/local/bin/paaped"]
CMD ["--config", "/etc/paapeos/config.toml"]
