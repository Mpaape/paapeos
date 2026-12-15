# The binary is built by CI (static, musl) and copied in: the image is the
# binary plus CA certificates, nothing else. The base is pinned by digest
# (the multi-architecture index of the `nonroot` tag); Dependabot proposes
# new digests.
FROM gcr.io/distroless/static-debian12:nonroot@sha256:afa5c872c891853ca7fcf1f12c3edb23f7eeef36189728842dd51042ff57f7ab
ARG TARGETARCH
COPY dist/paaped-${TARGETARCH} /usr/local/bin/paaped
EXPOSE 8080
USER nonroot:nonroot
ENTRYPOINT ["/usr/local/bin/paaped"]
CMD ["--config", "/etc/paapeos/config.toml"]
