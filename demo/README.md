# The demo network

```
phoniquiti --demo          # or: cargo run -- --demo
```

Then open http://127.0.0.1:8480. It needs no router and saves nothing. All of
it is invented: a router, the satellites Upstairs and Garage, and 24 devices.
The demo writes the same text as the router's `poll` command
(`docs/poll-format.md`), so everything behind it works as it would at home.
Screenshots and other public material may show this network and no other.

## The story

It starts with the program and repeats every 30 minutes:

| Minute | What happens |
|---|---|
| 0 | All well |
| 2 | A phone that was never seen before joins the router |
| 4 | The tablet moves from the router to Upstairs |
| 6 | Upstairs hangs: linked, but nothing answers |
| 8:30 | Upstairs drops completely, and its devices with it |
| 10 | Upstairs returns; its devices follow within half a minute |
| 11 | An aftershock: Upstairs is gone for 8 seconds |
| 14–15 | The router cannot be reached |
| 18–20 | Garage ignores pings, so it is degraded |

At the end of a loop the new phone leaves and the tablet comes back. The next
loop's phone has another address, so it is new again (for 80 hours).

The 30 days before are filled in: link quality for every minute, six outages,
a router restart, a few gaps and about 150 events.

## Scenes

`PHONIQUITI_DEMO_SCENE` holds one situation for ever, for screenshots and
interface tests: `calm`, `hung`, `down`, `degraded`, `unreachable` or
`new-device`. `hung`, `down` and `unreachable` begin after 30 calm seconds, so
that there is something to lose. With `unreachable` the page greys out about a
minute after the start.

```
PHONIQUITI_DEMO_SCENE=hung phoniquiti --demo
```
