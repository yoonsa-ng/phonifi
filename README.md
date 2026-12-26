<img src="docs/images/logo.png" width="96" alt="PhoniFi's logo">

# PhoniFi

**The dashboard your Orbi Pro wishes it had.**

PhoniFi is a self-hosted, UniFi-style web dashboard for the NETGEAR
Orbi Pro WiFi 6 (SXK80). Netgear gives you a dated admin page and an
upsell. Your router already knows the interesting things — satellite
backhaul rate, signal, per-client link rates, what's up and what quietly
died at 9:49 PM — it just never shows them to you. PhoniFi asks it
nicely, over SSH, and draws the picture.

![The dashboard with a fictional network](docs/images/dashboard.png)

![The time machine, pulled back to an outage in the night](docs/images/time-machine.png)

![One device: its way to the internet, and its day](docs/images/device.png)

![A day of the internet, with an outage in the night](docs/images/internet.png)

> **Status:** early. It runs at one home, on firmware V4.3.3.200. Everything
> that reads has been used there. Of the buttons, the lights and the ports have
> been used on a real router. The others are tested against a pretend one only,
> and the page says so before it asks.

## Why "PhoniFi"?

Ubiquiti's UniFi dashboard is beautiful. The SXR80's stock GUI is…
not. PhoniFi is exactly what the name says: a phony version of that
beautiful dashboard, built for a router whose own interface never got
the memo.

The program itself, its service and its folders are called `phoniquiti`,
which was the project's first name.

## What you get

- **Live topology** — Internet → router → satellites → every client,
  with friendly names instead of MAC addresses
- **Time machine** — pull a handle over the last day or week, and the map
  shows who was where, on which port and how well at that minute; every
  outage and arrival is a mark on the rail
- **What flows where** — one press, and the lines of the map get as wide as
  the traffic in them; light up one person's devices, one band or the cables,
  and the rest steps back
- **Backhaul panel** — negotiated rate, RSSI and SNR for every satellite
  link, with 24-hour history, so a degrading link is a chart, not a
  surprise
- **Internet health** — a check every few seconds, a strip of the day in green
  and red, and a verdict: the router, the cable to the modem, or your provider
- **Internet speed test** — download, upload and answer time, twice a day or
  when you press the button, as a chart, so you see what you really get
- **Alerts** — a satellite or the internet that went out, a router that got too
  hot, a device nobody has seen before: one list, newest first, with a count of
  what came since you last looked
- **Statistics** — the last day, week or month of internet traffic, of data by
  device and of every radio, all under one pointer
- **Timeline** — the internet, the router, the satellites and every device over
  one line of time, so you see what went out together;
  pick one device and it lists every arrival, departure and move of it
- **A page for every device** — its way to the internet with every link on it,
  then its signal, its traffic, its satellite's link and the internet over one
  line of time, so the guilty one gives itself away
- **People** — say whose a device is, and see who has what connected
- **Watched devices** — pick those that must not vanish, such as a camera or
  the storage, and every page says so when one does
- **Most active devices**, right now or over a day, and **Worth a look** — who moves the data, and what
  could be better: a cable that links too slowly, a weak signal, a crowded
  channel
- **Wi-Fi crowding** — how busy each channel is, how much of that is the
  router itself, and how many other networks it hears
- **Networks around you** — every Wi-Fi network in reach, drawn on the channels
  it takes, and which channel would be the quietest for you. **Optimize
  channels** shows what it would change and why, and moves the router there if
  you press Apply; never by itself
- **Ports** — every jack with its speed, its traffic and who is plugged in, now
  and in the last days; a tired cable that links at 100 Mbit/s stands out
- **Outage log** — every satellite drop and every internet outage timestamped;
  when the other room goes dark, there's a record of exactly when and for how
  long
- **Client table** — what each device moves right now, its link rate, signal and
  radio, with never-seen-before devices flagged
- **Devices by what they are** — phones, printers, lamps, told apart by what
  they say about themselves, their names and their makers, not by the router's
  guesses; give any of them your own name and type right on the page
- **Measured vs. negotiated** — optional scheduled iperf3 tests across
  the backhaul, charted against the rate the radios claim
- **Safe controls** — reboot a hung satellite from the couch, reboot the
  router, kick or block a client, switch off a port or the router's lights, move
  to a quieter channel;
  every action confirm-gated and logged
- **An experience score** — because a network that ruined your evening
  should have the decency to deduct its own points

## How it works

A single small service runs on a Raspberry Pi (or any Linux box on the
LAN), polls the router over SSH every few seconds, keeps history in a
local SQLite database, and serves the dashboard on your LAN and, if you
use it, your tailnet. Nothing is exposed to the public internet, nothing
phones home. It does two things out there: it knocks on 1.1.1.1 and
8.8.8.8 to see whether the internet answers, and it measures your line with
Cloudflare's public speed test. You can turn both off.
Every personal detail — addresses, device names, your topology — lives
in your config files, never in the code.

New here? Run it with `--demo` and click around a fictional network
first. That's also the network in all the screenshots.

## Try it

On a Raspberry Pi with a 64-bit system, unpack the
[latest download](https://github.com/yoonsa-ng/phonifi/releases/latest) and run
`./phoniquiti --demo` in it. Anywhere else, with [Rust](https://rustup.rs):

```sh
cargo run -- --demo
```

Then open http://127.0.0.1:8480. The network in it is invented. Within half an
hour a satellite hangs, drops and returns, and a new device shows up.

![A satellite hangs: linked, but nothing behind it answers](docs/images/hung.png)

## Requirements

- An Orbi Pro WiFi 6 router (SXR80) with SSH enabled (how: [orbi-sxr80-ssh](https://github.com/yoonsa-ng/orbi-sxr80-ssh)), and at least one
  satellite (SXS80) for the good panels
- A Linux host on the same LAN to run the service
- Optional: iperf3 on both ends for the measured-throughput tests

## Install

[docs/setup.md](docs/setup.md) goes through it step by step. In short: give
PhoniFi its own SSH key, locked on the router to one small script, then
install one program, one settings file and one systemd service.

SSH is not a feature of the stock firmware. How to add it, and keep it through
restarts, is in [orbi-sxr80-ssh](https://github.com/yoonsa-ng/orbi-sxr80-ssh).

## Good to know

- **A satellite tells less about its devices.** The router gives a signal in
  dBm for its own Wi-Fi devices; for those on a satellite there is only a
  score from 0 to 100, and link rates up to 15 minutes old.
- **A device's traffic is known on the router's own Wi-Fi**, and on a cable if
  the device has a port of the router to itself. Nobody counts it for those on a
  satellite.
- **The time machine knows places to five minutes.** Which port and which band
  it was is saved since version 0.0.0.8.
- **A warning is on the page only.** PhoniFi sends nothing to your phone,
  because that would need a service on the internet.
- **For a cable, "connected since" is what PhoniFi saw.** The router does
  not report it. A device that was there before PhoniFi started says "at
  least since".
- **A port's speed is the cable's into the router.** Behind a switch, all
  devices share it, and their own cables may be slower or faster.
- **Disconnect works for devices on the router's own Wi-Fi**, and most come
  back by themselves within seconds.
- **A satellite that hangs completely may ignore the reboot button.** The
  request travels over the network, and the satellite has to act on it. The
  page tells you whether it came back.
- **The speed test ends at the cable.** Over a 1 Gbit/s port it shows about
  940 Mbit/s at most, however fast the satellite link is.
- **Only the first satellite is speed-tested.**
- **Not every device says what it is.** Such a one gets a plain icon until you
  pick a type. Every five minutes PhoniFi asks all devices, the way a phone
  looks for a printer; `[identify]` in the settings turns that off.

## Safety

- The router accepts a short list of commands from PhoniFi's key: read,
  reboot the router, reboot a satellite, disconnect or block a device, switch
  its lights or one of its ports, move its Wi-Fi to another channel. Everything else is refused by the
  [script on the router](router/phoniquiti-gate).
- PhoniFi never asks for or stores the router's password.
- The page has no login. It answers private addresses only, and refuses
  whatever arrives through a proxy or tunnel. Anyone on your network can open
  it, so leave the buttons off if you share your network with people who
  should not press them. They are off until you turn them on.

## Develop

```sh
cargo test
sh tests/gate_test.sh    # the router's script, against pretend tools
```

[docs/api.md](docs/api.md) describes what the page reads,
[docs/poll-format.md](docs/poll-format.md) what the router sends, and
[demo/README.md](demo/README.md) the invented network.

---

*PhoniFi is an independent project. It is not affiliated with,
endorsed by, or sponsored by Ubiquiti Inc. or NETGEAR. UniFi and
Ubiquiti are trademarks of Ubiquiti Inc.; Orbi and NETGEAR are
trademarks of NETGEAR, Inc. MIT licensed.*
