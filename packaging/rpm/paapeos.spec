# The RPM packages of paapeOS, written by build.sh from binaries already
# built (static, the same as the release's): nothing is compiled here.
# build.sh appends the %%files sections and defines %%{payload}, the directory
# that holds everything laid out as installed.
%global debug_package %{nil}
%global __os_install_post %{nil}
%global _build_id_links none
# Static binaries: they need no library of the system.
AutoReqProv: no

Name: paapeos
Version: @VERSION@
Release: 1
Summary: command line and terminal interface of paapeOS
License: Apache-2.0
URL: https://github.com/Mpaape/paapeos

%description
See and operate a home lab from a terminal: the paapeos command, its
interactive interface (paapeos tui), manual pages and shell completions. It
talks to a paapeOS server, on this machine or another.

%package -n paapeos-server
Summary: paapeOS server
AutoReqProv: no
Requires(post): systemd
Requires(preun): systemd
Requires(postun): systemd

%description -n paapeos-server
The server of paapeOS: the web interface, the JSON API and the MCP tools, as
a systemd service. Once installed it listens only on this machine, until
/etc/paapeos/config.toml says otherwise.

%package -n paapeos-agent
Summary: paapeOS machine agent
AutoReqProv: no
Requires(pre): /usr/sbin/useradd
Requires(post): systemd
Requires(preun): systemd
Requires(postun): systemd

%description -n paapeos-agent
Joins this machine to the pool of a paapeOS server, reports its capacity and
load, and runs the tasks the scheduler places on it, as a user without
privileges. It starts only once the machine has joined.

%prep
%build

%install
cp -a %{payload}/usr %{payload}/etc %{buildroot}/
install -d %{buildroot}%{_mandir}/man1
cp -a %{payload}/man/*/*.1.gz %{buildroot}%{_mandir}/man1/

%post -n paapeos-server
set -e
# One operator credential, created once and never replaced by a package.
# systemd loads it for the service; only root reads the file in /etc.
install -d -m 0755 -o root -g root /etc/paapeos
if [ ! -e /etc/paapeos/operator.token ]; then
  umask 077
  token=$(od -An -N32 -tx1 /dev/urandom | tr -d ' \n')
  [ "${#token}" -eq 64 ]
  printf '%s\n' "$token" > /etc/paapeos/operator.token
  unset token
  echo "paapeos-server: the operator token is in root-only /etc/paapeos/operator.token" >&2
fi
chown root:root /etc/paapeos/operator.token
chmod 0600 /etc/paapeos/operator.token
# Enabled on the first install; later, what the administrator chose stays.
if [ "$1" -eq 1 ]; then
  systemctl enable paapeos.service >/dev/null 2>&1 || :
fi
if [ -d /run/systemd/system ]; then
  systemctl daemon-reload >/dev/null 2>&1 || :
  if [ "$1" -eq 1 ]; then action=start; else action=try-restart; fi
  systemctl "$action" paapeos.service >/dev/null 2>&1 ||
    echo "paapeos-server: the service did not start; see: journalctl -u paapeos" >&2
fi

%preun -n paapeos-server
if [ "$1" -eq 0 ]; then
  systemctl disable --now paapeos.service >/dev/null 2>&1 || :
fi

%postun -n paapeos-server
if [ -d /run/systemd/system ]; then
  systemctl daemon-reload >/dev/null 2>&1 || :
fi
if [ "$1" -eq 0 ] && { [ -e /var/lib/private/paapeos ] || [ -e /var/lib/paapeos ]; }; then
  # The audit log and the history are the owner's: left, and said.
  echo "paapeos-server: kept /var/lib/private/paapeos (audit log, history); remove it by hand if you no longer want it"
fi

%pre -n paapeos-agent
if ! getent passwd paapeos-agent >/dev/null; then
  useradd --system --user-group --home-dir /var/lib/paapeos-agent --no-create-home \
    --shell /sbin/nologin paapeos-agent
fi

%post -n paapeos-agent
install -d -m 0700 -o paapeos-agent -g paapeos-agent /var/lib/paapeos-agent
if [ -d /run/systemd/system ]; then
  systemctl daemon-reload >/dev/null 2>&1 || :
  # A restart would end the tasks that run now: the administrator chooses when.
  if [ "$1" -gt 1 ] && systemctl --quiet is-active paapeos-agent.service; then
    echo "paapeos-agent: updated; the running agent is still the old one until: systemctl restart paapeos-agent"
  fi
fi

%preun -n paapeos-agent
if [ "$1" -eq 0 ]; then
  systemctl disable --now paapeos-agent.service >/dev/null 2>&1 || :
fi

%postun -n paapeos-agent
if [ -d /run/systemd/system ]; then
  systemctl daemon-reload >/dev/null 2>&1 || :
fi
if [ "$1" -eq 0 ]; then
  # Unlike a Debian remove, RPM has no purge: removing the package removes
  # the machine's credential and scratch directories, of no use without it.
  # The account stays, as on every RPM system, so its id is never reused.
  rm -rf /var/lib/paapeos-agent
fi

