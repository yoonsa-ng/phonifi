# Setup

The examples use `192.168.1.1` for the router. Run the commands on the Linux
machine that will run PhoniFi, in a copy of this repository or in the unpacked
[download](https://github.com/yoonsa-ng/phonifi/releases), unless a step says
otherwise. The program, its user and its folders are called `phoniquiti`,
the first name of this project.

## 1. SSH on the router

Follow [orbi-sxr80-ssh](https://github.com/yoonsa-ng/orbi-sxr80-ssh) until
`ssh root@192.168.1.1` logs in from this machine.

## 2. A user and a key for PhoniFi

```sh
sudo useradd --system --home-dir /var/lib/phoniquiti --shell /usr/sbin/nologin phoniquiti
sudo install -d -o phoniquiti -g phoniquiti -m 700 /var/lib/phoniquiti
sudo install -d -g phoniquiti -m 750 /etc/phoniquiti
sudo -u phoniquiti ssh-keygen -t ed25519 -N '' -C phoniquiti -f /var/lib/phoniquiti/router_key
```

## 3. The router's side

Put the script on the router, and the key, locked to that script:

```sh
ssh root@192.168.1.1 'cat > /usr/sbin/phoniquiti-gate' < router/phoniquiti-gate
{ printf 'command="/bin/sh /usr/sbin/phoniquiti-gate",restrict '
  sudo cat /var/lib/phoniquiti/router_key.pub
} | ssh root@192.168.1.1 'cat >> /root/.ssh/authorized_keys'
```

Save the router's host key, and compare its fingerprint with the one you know:

```sh
ssh-keyscan -t ed25519 192.168.1.1 | sudo tee /etc/phoniquiti/known_hosts
sudo ssh-keygen -lf /etc/phoniquiti/known_hosts
```

Now check the lock. This must print `refused`:

```sh
sudo -u phoniquiti ssh -i /var/lib/phoniquiti/router_key -o IdentitiesOnly=yes \
  -o UserKnownHostsFile=/etc/phoniquiti/known_hosts root@192.168.1.1 id
```

**This lasts until the router restarts.** The router rebuilds its system
folders at every start. To keep both, add them to the boot image that
orbi-sxr80-ssh describes, and write it as described there:

- `usr/sbin/phoniquiti-gate`: the script, unchanged
- `authorized_keys`: your present keys, plus the line you just added

Without that, PhoniFi says after a restart that the router cannot be
reached, until you repeat this step.

Coming from an older version, put the new script on the router too. An old one
keeps working, but it does not report the ports, the temperature, the internet
speed or how busy the channels are.

## 4. Install

**With the download**, for a Raspberry Pi or another 64-bit ARM machine
(`uname -m` says `aarch64`), the program is ready:

```sh
sudo install -m 755 phoniquiti /usr/local/bin/phoniquiti
```

**Or build it.** That needs [Rust](https://rustup.rs) and a C compiler
(`sudo apt install build-essential`).

```sh
cargo build --release
sudo install -m 755 target/release/phoniquiti /usr/local/bin/phoniquiti
```

Then, either way:

```sh
sudo install -g phoniquiti -m 640 examples/config.example.toml /etc/phoniquiti/config.toml
sudo install -g phoniquiti -m 640 examples/aliases.example.json /etc/phoniquiti/aliases.json
```

Edit `/etc/phoniquiti/config.toml`; every setting is explained in it. Set at
least the router's address and the `[canary]`, a wired device behind the
satellite that is always on. Remove `[speedtest]`, `[internet_speed]` and
`[neighbours]` if you don't want them; section 5 says what they need. Make
`aliases.json` a plain `{}` and name your devices on the page, or list the
names you already have there. A name typed on the page counts more.

```sh
sudo -u phoniquiti phoniquiti --check
sudo install -m 644 systemd/phoniquiti.service /etc/systemd/system/phoniquiti.service
sudo systemctl daemon-reload
sudo systemctl enable --now phoniquiti
```

Open `http://<this machine>:8480`.

Later updates can come from another computer: `scripts/deploy-pi.sh` builds for
a Raspberry Pi, installs, checks, and goes back to the old build if a check
fails.

## 5. If you like

**Speed test.** Install `iperf3` on this machine, and run `iperf3 --server` on
a wired device behind the satellite. Name that device under `[speedtest]`.

**Internet speed and the networks around you.** PhoniFi's own service may
not use the internet, and may not give orders to a Wi-Fi card. Two small helpers
do that, each in a cage of its own: they cannot see the router's key, the
settings or the history. The first may use the internet but nothing at home, the
second only the Wi-Fi card. They run only when PhoniFi asks.

```sh
sudo apt install curl iw
sudo install -m 644 systemd/phoniquiti-speed.* systemd/phoniquiti-scan.* /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now phoniquiti-speed.path phoniquiti-scan.path
```

Then add `[internet_speed]`, `[neighbours]` or both to the settings, as in the
example. A speed test at 1 Gbit/s uses about 600 MB each way. If a result does
not come, `journalctl -u phoniquiti-speed -u phoniquiti-scan` says why. They need
systemd 248 or newer; `scripts/deploy-pi.sh` installs them by itself.

**Over a VPN.** Add the VPN's range to `allow_ranges` under `[server]`, for
Tailscale `"100.64.0.0/10"`, and allow it in the service too:

```sh
sudo systemctl edit phoniquiti
```

```ini
[Service]
IPAddressAllow=100.64.0.0/10
```

**Other addresses for the internet check.** PhoniFi knocks on 1.1.1.1 and
8.8.8.8. If you name others under `[internet]`, allow them in the service the
same way.

**The buttons.** Turn on the ones you want under `[controls]`. Lights, ports,
blocking and channels need the script on the router that came with this version.

- `lights` switches the router's own lights off, not those of the satellites.
- `ports` switches the router's jacks off, except the one to the internet, one
  with a satellite behind it, and the one PhoniFi's own computer is on.
- `block` cuts a device off from the internet and from everything on the
  router. On a satellite it can stay on the Wi-Fi and reach other devices
  there. A phone with a private address comes back with another one.

- `channels` lets "Optimize channels" on the Wi-Fi page move the router to a
  quieter channel. It only ever happens when you press Apply. `dfs_channels` also
  allows the 5 GHz channels that radar uses, too: the router listens there for
  a minute before it sends, and has to leave if it hears any.

The router forgets all of them when it restarts. PhoniFi remembers the first
three and does them again a few minutes later; channels are left to the router.
To get everything back without it, restart the router while PhoniFi is off.

**This machine and a 3D printer.** See `[extras]`.

Restart PhoniFi after a change: `sudo systemctl restart phoniquiti`.
