# The binary is built by CI (static, musl) and copied in: the image is the
# binary plus CA certificates, nothing else.
FROM gcr.io/distroless/static-debian12:nonroot
ARG TARGETARCH
COPY dist/paaped-${TARGETARCH} /usr/local/bin/paaped
EXPOSE 8080
USER nonroot:nonroot
ENTRYPOINT ["/usr/local/bin/paaped"]
CMD ["--config", "/etc/paapeos/config.toml"]
