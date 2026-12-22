# Use a phone as a machine

An old Android phone can lend its processors and memory to the pool. It runs
plain programs under the terminal app Termux, without root
([ADR 51](../adr/0051-phones-as-machines.md),
[what differs](../reference/agent.md#android)).

**No real phone has tried this yet.** CI builds the agent for Android and
runs none of it. [Record the first one](#record-the-first-phone).

You need Android 7 or later on a 64-bit Arm phone, a server with the pool on
and reached over HTTPS, and an operator. Update the server first: an older one
refuses an Android machine.

## 1. Install the apps, from one source

From [F-Droid](https://f-droid.org), install:

- [Termux](https://f-droid.org/packages/com.termux/), the terminal;
- [Termux:Boot](https://f-droid.org/packages/com.termux.boot/), which starts
  the agent with the phone;
- [Termux:API](https://f-droid.org/packages/com.termux.api/), which reads the
  battery.

Termux's GitHub releases work too, but take all three from **one** source:
add-ons from another one do not work with the app. Open Termux:Boot once.
In Termux:

```sh
pkg update
pkg install termux-api
```

Without the battery reading the phone says nothing of its power, and gets no
task (`power_unknown`).

## 2. Enrol it

Make the code on a computer. The token lasts 15 minutes by default, little
when the apps are not installed yet:

```sh
paapeos pool enroll --phone --ttl 1h
```

The web page `/pool/enrol` shows the same code under a new token. Scan it
with the phone. The page it opens has a button that copies one line: paste it
in Termux. The line downloads the install script from your server, checks it,
and runs it: the script puts `paapeos-agent` in Termux's programs, joins the
pool and writes the script Termux:Boot runs. It never asks for root.

The token is after `#` in the address, which a browser does not send, so it
reaches no server log. It works once.

When the server gives no install script, the page says to download
`paapeos-agent-<version>-aarch64-linux-android.tar.gz` from a release
([verify it](verify-a-release.md)), unpack it in Termux and run
`./paapeos-agent install` there.

`install` prints the command that starts the agent. Run it, or restart the
phone. `paapeos pool` on the computer then lists the phone.

## 3. Keep Android from ending the agent

- **Battery optimisation:** in Android's settings for Termux (and Termux:Boot
  and Termux:API), allow it to run in the background without restrictions.
  Many makers add savers of their own, which end apps despite that.
- **The child-process limit of Android 12 and later:** Android ends the
  processes of an app beyond a small number for the whole phone ("phantom
  processes"), and a build task is many processes. On Android 14 and later,
  developer options may offer *Disable child process restrictions*. On 12 and
  13 it takes `adb` from a computer:

  ```sh
  # Android 12L and 13
  adb shell "settings put global settings_enable_monitor_phantom_procs false"
  # Android 12
  adb shell "/system/bin/device_config set_sync_disabled_for_tests persistent"
  adb shell "/system/bin/device_config put activity_manager max_phantom_processes 2147483647"
  ```

  It lifts the limit for every app. Makers differ: see
  [Termux's report](https://github.com/termux/termux-app/issues/2366).

## 4. Start on boot

Termux:Boot runs `~/.termux/boot/paapeos-agent` when the phone starts, once
that app has been opened after its installation. Some phones run it only
after the first unlock. Restart the phone and check that `paapeos pool` shows
it online again; its log is `agent.log` in the agent's directory.

## 5. Give it small tasks

A phone takes tasks only from a profile whose `phones` allows it. A profile
of its own keeps them small:

```toml
[pool.profiles.phone]
commands = ["sh"]
runners = ["process"]
phones = "only"
max_cpu_millis = 2000
max_memory_bytes = 1073741824
max_timeout_seconds = 600
```

`[pool.power]` gives no new task to a phone that is unplugged, hot or low on
charge ([configuration](../reference/configuration.md#poolpower)).

## Look after the battery

A phone that works plugged in for months is hard on its battery.

- Use the charge limit where the phone has one (often a setting that stops at
  about 80%).
- Where it has none, put the charger on a smart plug that charges it now and
  then, or run it without the battery if the device really supports that.
- Take off the case, keep it out of the sun and give it air. Do not stack
  phones.
- Look at it now and then. **A swollen battery** lifts the screen or the
  back, opens a seam, or makes the phone rock on a flat table. Stop using it,
  unplug it, do not press or pierce it, keep it away from what burns and take
  it to battery recycling.

## Linux on a phone

A phone that runs a mainline Linux (postmarketOS, for instance) takes the
ordinary Linux agent, with plain tasks and containers: enrol it
[like any machine](enroll-a-machine.md), with `--phone` on `join` so that the
power rules apply. What works is different for every device: check yours in
the distribution's own list, such as
[postmarketOS's](https://wiki.postmarketos.org/wiki/Devices). A Kubernetes
node on a phone is not recommended.

## Remove the phone

In Termux, run the line of the page with `sh "$f" --uninstall` in place of the
token and `--url` ([the lines](../reference/install.md#the-lines)), or:

```sh
paapeos-agent uninstall --purge
rm "$PREFIX/bin/paapeos-agent"
```

Stop a running agent first. Then remove the machine on the computer:
`paapeos pool remove <id>`. Before giving the phone away, delete Termux's
data too.

## Record the first phone

Nothing here has been seen on a real device. When you try one, write down the
model, the Android version and the source of the apps, then:

| Check | What to note |
|---|---|
| Camera | whether the code opens the page, and the button copies the line |
| Install | whether the line finishes, and how long it takes |
| Battery | the charge, temperature and power `paapeos pool show` reports, plugged in and not |
| A task | whether a task of the phone's profile runs and reports |
| Screen off | whether it stays online for an hour, then overnight, and after which settings of step 3 |
| Restart | whether it comes back by itself, and whether it needed an unlock |
| Heat | the highest temperature under tasks |
