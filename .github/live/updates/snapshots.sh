#!/usr/bin/env bash
# test: paapeos-providers live_snapshots snapshots
# A cluster of one node (kind) with the CSI hostpath driver and the snapshot
# controller, the updater's account of deploy/kubernetes/updates.yaml, and a
# Deployment in `web` that keeps a file on a claim.
. "$(dirname "$0")/../_lib/common.sh"

repository=$PWD
node=kindest/node:v1.35.8@sha256:07b2536e30b803ed61d1677a79df6115f798ce64c80f9e22f6ed45afd09323c0
# external-snapshotter v8.7.1 and csi-driver-host-path v1.19.0, by commit.
snapshotter=9aea5b81a82aa262567bb4345c1caf2510d026dc
hostpath=6fab18ae4fc4f486193b618114eeb817d9929242
old=busybox:1.36@sha256:73aaf090f3d85aa34ee199857f03fa3a95c8ede2ffd4cc2cdb5b94e566b11662
new=busybox:1.37@sha256:5b0da975d434fb4475a57a353c505122dffbe8b066b7414a3a4391e20bc41028

curl --fail --silent --show-error --location -o "$LIVE_DIR/kind" \
  https://github.com/kubernetes-sigs/kind/releases/download/v0.33.0/kind-linux-amd64
echo "aee6151561422756b764a4ae28e7f44cda5af5a9eead3cc9985112b1de8d8e0d  $LIVE_DIR/kind" | sha256sum -c -
chmod +x "$LIVE_DIR/kind"
"$LIVE_DIR/kind" create cluster --name live --image "$node" --wait 120s

trap 'kubectl get pods,pvc,volumesnapshots -A || true; kubectl get events -A --sort-by=.lastTimestamp | tail -n 40 || true' ERR

kubectl apply -k "https://github.com/kubernetes-csi/external-snapshotter//client/config/crd?ref=$snapshotter"
kubectl apply -k "https://github.com/kubernetes-csi/external-snapshotter//deploy/kubernetes/snapshot-controller?ref=$snapshotter"
kubectl -n kube-system rollout status deployment/snapshot-controller --timeout=180s

git clone --quiet https://github.com/kubernetes-csi/csi-driver-host-path "$LIVE_DIR/hostpath"
git -C "$LIVE_DIR/hostpath" checkout --quiet "$hostpath"
"$LIVE_DIR/hostpath/deploy/kubernetes-1.35/deploy.sh"

kubectl create namespace paapeos
kubectl create namespace web
# The rules a person is told to apply, as they are.
kubectl apply -f "$repository/deploy/kubernetes/updates.yaml"

kubectl apply -f - <<YAML
apiVersion: storage.k8s.io/v1
kind: StorageClass
metadata:
  name: csi-hostpath-sc
provisioner: hostpath.csi.k8s.io
reclaimPolicy: Delete
volumeBindingMode: Immediate
---
apiVersion: v1
kind: PersistentVolumeClaim
metadata:
  name: site-data
  namespace: web
spec:
  storageClassName: csi-hostpath-sc
  accessModes: [ReadWriteOnce]
  resources:
    requests:
      storage: 64Mi
---
# Of the storage kind ships with, which takes no snapshots.
apiVersion: v1
kind: PersistentVolumeClaim
metadata:
  name: local-data
  namespace: web
spec:
  storageClassName: standard
  accessModes: [ReadWriteOnce]
  resources:
    requests:
      storage: 64Mi
---
apiVersion: apps/v1
kind: Deployment
metadata:
  name: site
  namespace: web
spec:
  replicas: 1
  strategy:
    type: Recreate
  selector:
    matchLabels: {app: site}
  template:
    metadata:
      labels: {app: site}
    spec:
      terminationGracePeriodSeconds: 1
      containers:
        - name: app
          image: $old
          command: [sh, -c, "test -f /data/marker || echo 'before the update' > /data/marker; sync; sleep infinity"]
          readinessProbe:
            exec: {command: [test, -s, /data/marker]}
          volumeMounts:
            - {name: data, mountPath: /data}
      volumes:
        - name: data
          persistentVolumeClaim: {claimName: site-data}
---
apiVersion: apps/v1
kind: Deployment
metadata:
  name: local
  namespace: web
spec:
  replicas: 1
  selector:
    matchLabels: {app: local}
  template:
    metadata:
      labels: {app: local}
    spec:
      terminationGracePeriodSeconds: 1
      containers:
        - name: app
          image: $old
          command: [sleep, infinity]
          volumeMounts:
            - {name: data, mountPath: /data}
      volumes:
        - name: data
          persistentVolumeClaim: {claimName: local-data}
---
apiVersion: apps/v1
kind: Deployment
metadata:
  name: host
  namespace: web
spec:
  replicas: 0
  selector:
    matchLabels: {app: host}
  template:
    metadata:
      labels: {app: host}
    spec:
      containers:
        - name: app
          image: $old
          volumeMounts:
            - {name: files, mountPath: /files}
      volumes:
        - name: files
          hostPath: {path: /tmp}
YAML
kubectl -n web rollout status deployment/site --timeout=240s
kubectl -n web rollout status deployment/local --timeout=240s

secret() { # <key of the updater's Secret>
  kubectl -n paapeos get secret paapeos-updater -o "jsonpath={.data.$1}" | base64 -d
}
live_until 60 "the updater's token" bash -c \
  "kubectl -n paapeos get secret paapeos-updater -o jsonpath='{.data.token}' | grep -q ."
token=$(secret token)
live_keep token "$token"
secret 'ca\.crt' > "$LIVE_DIR/ca.crt"

live_export URL "$(kubectl config view --minify -o 'jsonpath={.clusters[0].cluster.server}')"
live_export TOKEN_FILE "$LIVE_DIR/token"
live_export CA_FILE "$LIVE_DIR/ca.crt"
live_export OLD_IMAGE "$old"
live_export NEW_IMAGE "$new"
