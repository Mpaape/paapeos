# 58. A virtual machine for a task, as one process of QEMU

Date: 2026-12-23. Status: proposed.

## Context

The agent runs a task as a process or in a container ([ADR 9](0009-machine-pool-and-scheduler.md),
[ADR 10](0010-agent-protocol.md)). A container shares the machine's kernel:
it is not a wall for code nobody has read, it needs an engine, and it cannot
give a task a kernel of its own. Neither runner limits the disk a task
fills. A virtual machine does all three.

A task is short, and nothing of it is kept but its output and its files. What
is needed is to start a machine from an image, put files in, run one program,
get its output, its exit code and its files, and throw the machine away.

## Decision

The agent has a third runner, `vm`. Each attempt is **one process of QEMU**,
started and killed as any other task's process is: the time limit, the lease
and a cancel need nothing new.

- **The task names an image by its digest** (`sha256:...` of a qcow2 file),
  and a program. A profile lists the images it allows (`vm_images`). The
  agent takes the file from its `images` directory, from its bundles, or from
  the server, where an operator sends it once as a bundle, and hashes it
  before every start. An image that names another file (a backing file, a data
  file) is refused: it would show the guest what the agent can read.
- **Any image with cloud-init, and nothing of ours in it.** The agent writes a
  FAT volume with the label `CIDATA`, where cloud-init's NoCloud source looks.
  Its `user-data` is a shell script, not a list of `runcmd`: every
  implementation of cloud-init runs one, with no quoting between YAML and the
  shell. The task's program, arguments and environment are a second file of
  that volume, read by the guest's shell, which the program then replaces.
- **Files go in and out as tar archives on plain virtio disks.** The scratch
  directory is one disk. `/work` is an empty disk of the size the task asked
  for. The last disk has the exit code in its first sector, then an archive
  of the directory the task keeps, and only regular files are taken from it.
  9p and virtiofs need support in the guest's kernel, and virtiofs a daemon
  on the machine.
- **The output has a virtio port of its own.** What was planned was to read
  the serial console, but the kernel's messages and the image's own mix with
  the task's there. The port is connected to the emulator's standard output;
  the console goes to its standard error, of which the agent keeps the last
  4 KiB and adds them to the output only when the guest did not do its part.
- **Secrets are in the seed volume only**, in a directory of mode 0700, and
  removed with the attempt. The command line shows sizes and file names.
- **The image is never written.** What the guest changes goes to a temporary
  file in the attempt's directory.
- **Every limit of the guest is enforced**: whole processors (rounded up),
  memory, the size of `/work`, time, and no network card at all when the task
  must have no network. The disk a task asks for is the size of `/work` and is
  what is reserved, as with the other runners. What is written beside it is
  not: the archive of the inputs, what the guest changes in its own system, up
  to the image's virtual size, and the volume the kept directory comes back
  in, up to twice `/work`.
- **Offered on Linux and macOS**, for the machine's own architecture, when
  QEMU answers and the machine has 512 MiB of memory or more. It uses the
  processor's support when it can and emulates when it cannot, which works
  and is about ten times slower.

What was tried first, on hosted runners with QEMU 10.2: Alpine 3.23 and
Debian 13 cloud images on `x86_64` with KVM, and Alpine 3.23 on `aarch64`
without it. In each the seed was found, the tar was read from the disk, and
the output came out clean. It also taught this:

- The port must not be connected to QEMU's `stdio`: its input ends at once,
  QEMU then says that nobody listens, and the guest waits for ever to write.
- Debian's kernel does not start without a graphics card, so there is one.
- Debian waits two minutes for a network when it has no card; Alpine does not.

## Consequences

A task can have a system of its own, on any machine with QEMU, with no
service to run and no account to give. It costs a start each time: ten
seconds for Alpine, and the memory of a whole system, so a task asks for at
least 256 MiB.

There is no way to ask the guest to stop: a cancelled task's machine is
turned off as if the power had failed. The files of a task that failed are
not taken out, as with the other runners.

A task that may use the network reaches it through QEMU's user network, as
the agent's user would: also the services that listen only on the machine
itself. A profile for code nobody has read should say `network = false`.

The task's standard output and standard error arrive as one stream.

GPUs are not handed over: a task that needs one never goes to this runner.
On `x86_64` a guest starts with a BIOS, which the cloud images of the usual
distributions support; an image that only starts with UEFI does not run there.
Windows can run QEMU, but the way the output is read depends on `/dev/stdout`:
the runner is not offered there yet.

`fatfs` 0.3.6 (MIT) writes the volume. It is small and has had no release
since 2023; the parts used are a page of its documentation.

## Alternatives

- **libvirt.** `virt` 0.5.0 binds the C library and is LGPL-2.1, which
  `deny.toml` refuses; `libvirt` 0.1.0 is from 2017; the client of
  [ADR 57](0057-libvirt-remote-protocol.md) only reads. It also needs a daemon
  and an account on it.
- **The API of Proxmox.** It needs a Proxmox host. It may become a runner of
  the server's own, as Kubernetes is; it does not replace this one.
- **Firecracker or Cloud Hypervisor.** They start faster, need KVM, a kernel
  apart from the image, and are packaged by few distributions.
- **QEMU's control socket (QMP).** It could ask the guest to shut down. Nothing
  of the guest is kept, so there is nothing to shut down in order.
- **SSH into the guest.** It needs a network, a key in the image and a wait
  for a server to answer.
