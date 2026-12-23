# How to install without a registry

Use this when the machines that run paapeOS cannot pull the image from the
registry: an air-gapped network, or a private image.

Each release carries the image as an archive per architecture,
`paapeos-image-<version>-<arch>.tar`, listed in `SHA256SUMS`.

1. Download the archive for your architecture and `SHA256SUMS` from the
   release, and check it:

   ```sh
   sha256sum --check --ignore-missing SHA256SUMS
   ```

2. Load it where the container runtime can see it:

   ```sh
   docker load -i paapeos-image-0.15.0-amd64.tar          # Docker
   k3s ctr images import paapeos-image-0.15.0-amd64.tar   # k3s, on every node
   ```

   On other Kubernetes distributions, import it with the node's runtime
   (`ctr -n k8s.io images import` for containerd) on every node that may run
   the pod.

3. Deploy as usual ([Docker Compose](../tutorials/first-deploy-compose.md) or
   [Kubernetes](../tutorials/first-deploy-kubernetes.md)). The manifests use
   `imagePullPolicy: IfNotPresent`, so a loaded image is used without
   contacting a registry.

Without containers at all, run the static binary instead:
[Run with systemd](run-with-systemd.md).
