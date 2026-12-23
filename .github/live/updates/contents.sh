#!/usr/bin/env bash
# Two images with libraries of their own beside the ones their system's
# packages own, in a registry of the runner's Docker. The versions are old on
# purpose: what the reader says is compared with them exactly.
. "$(dirname "$0")/../_lib/common.sh"

registry=127.0.0.1:5000
docker run -d --name registry -p "$registry:5000" \
  "$(live_image registry 3.1.1@sha256:325b4b29b041e82803abeb703e201655e4e23ab83264ec1a7c9ddb0a5b14a6e0)"
live_wait "http://$registry/v2/"

# A small program whose executable lists the crates it was built from.
cargo install cargo-auditable --version 0.7.8 --locked --root "$LIVE_DIR/tools"
program="$LIVE_DIR/program"
mkdir -p "$program/src" "$LIVE_DIR/alpine" "$LIVE_DIR/rocky"
cat > "$program/Cargo.toml" <<'TOML'
[package]
name = "program"
version = "0.1.0"
edition = "2021"

[dependencies]
itoa = "=1.0.9"

[workspace]
TOML
echo 'fn main() { println!("{}", itoa::Buffer::new().format(std::process::id())); }' > "$program/src/main.rs"
(cd "$program" && PATH="$LIVE_DIR/tools/bin:$PATH" CARGO_TARGET_DIR="$program/target" cargo auditable build --release)
cp "$program/target/release/program" "$LIVE_DIR/alpine/program"

alpine=$(live_image alpine 3.23.4@sha256:5b10f432ef3da1b8d4c7eb6c487f2f5a8f096bc91145e68878dd4a5019afde11)
cat > "$LIVE_DIR/alpine/Dockerfile" <<DOCKER
FROM $alpine
RUN apk add --no-cache python3 py3-pip py3-urllib3 npm
# The system's own are there, or the test would prove nothing.
RUN ls /usr/lib/python3*/site-packages/urllib3-*.dist-info/METADATA /usr/lib/node_modules/npm/package.json
RUN pip install --break-system-packages --no-cache-dir --no-deps idna==3.6
RUN mkdir /app && cd /app && npm install --no-audit --no-fund minimist@1.2.5
COPY program /usr/local/bin/program
DOCKER

rocky=$(live_image rockylinux/rockylinux 9.7@sha256:53f4c6dcb34e1403bd93207351f0af9a593610faeb7165cb8a037346765199b0 9)
cat > "$LIVE_DIR/rocky/Dockerfile" <<DOCKER
FROM $rocky
RUN dnf install -y python3-pip && dnf clean all
RUN grep -l '^rpm' /usr/lib/python3*/site-packages/pip-*.dist-info/INSTALLER
RUN pip3 install --no-cache-dir --no-deps idna==3.6
DOCKER

for system in alpine rocky; do
  docker build --quiet --tag "$registry/lab/$system:1" "$LIVE_DIR/$system"
  docker push --quiet "$registry/lab/$system:1"
  digest=$(docker image inspect -f '{{index .RepoDigests 0}}' "$registry/lab/$system:1")
  live_export "${system^^}_DIGEST" "${digest#*@}"
done

live_export URL "http://$registry"
live_export HOST "$registry"
