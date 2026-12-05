# Remote access: phone and tablet

Status: step 1 built (2026-11-15), with local-network and own-proxy serving added
(2026-12-05). Steps 2 to 4 not started. This is the roadmap's phases 8
and 9 for a single user with several devices.

## Goal

Leave the Mac running and use Muster from a phone or tablet, at home or away. Every
session keeps running on the Mac; the other device only draws the board and terminals.

- **Tablet:** the same UI as the desktop app, in the browser, installed to the home
  screen.
- **Phone:** a layout made for a small screen: which cards need you, then one card at a
  time (terminal, chat, approvals).

## Decisions

- **Tailscale by default, but not required.** The daemon is a shell on the Mac.
  `tailscale serve` gives HTTPS with a real certificate, works away from home, and opens
  nothing to the internet, so it is the default. Serving is kept apart from pairing,
  though: the same listener can instead take plain HTTP on the local network, or sit
  behind the user's own reverse proxy or tunnel. Pairing, device tokens and origin
  checks work the same in all three.
- **A web app, not a native app.** The daemon serves the same front end the desktop app
  uses. Installed to the home screen it opens like an app. No App Store and no paid Apple
  developer account.
- **Per-device tokens.** Each device is paired with a one-time link (QR code) and gets
  its own token, which can be revoked on its own. The master token never leaves the Mac.
- **A separate listener.** Remote connections arrive on their own port, so the daemon
  knows a connection is remote without trusting addresses (everything `tailscale serve`
  or a local proxy forwards comes from loopback). In local-network mode the port is on
  every interface but takes only private addresses.

## Steps

1. **Serve the app over Tailscale, with pairing. Built.**
   - Settings → Remote access: the switch, the address, "Pair a device" (QR code and
     link), the list of paired devices with Unpair.
   - The daemon's second listener (`127.0.0.1:7318`) serves the web app, `/pair` and
     `/ws`. Turning it on runs `tailscale serve --bg --https=8443 …`; turning it off
     removes that again.
   - The page pairs from `#pair=<code>` and keeps its device token. An unpaired device
     sees how to pair instead of a token prompt.
   - The app bundle carries the web app in `Contents/Resources/web`.
   - Also served without Tailscale (2026-12-05): on the local network, or behind the
     user's own proxy or tunnel. See "Ways to serve it".
   - Tests: `crates/musterd/tests/remote.rs` (with a stand-in `tailscale`). It was also
     checked once against the real Tailscale on this Mac: page and assets over HTTPS,
     pairing, a device session over `wss://`, revocation, and switching off.
2. **Tablet polish.** A web app manifest and icons, so it installs to the home screen.
   A key row above the on-screen keyboard for terminals (Esc, Ctrl, Tab, arrows, Ctrl-C).
   Touch dragging of cards. Hide what only works on the Mac, such as the folder picker.
3. **Phone layout.** Below a set width: a list of cards grouped by status (needs you,
   working, done), then a full-screen card with the terminal or chat, approve and deny
   buttons, and the key row.
4. **Alerts on the phone** through ntfy: a card needs you, a card is done.

## Ways to serve it

Pick one in Settings → Remote access, then turn it on.

- **Tailscale** (default). The first time, Tailscale may need HTTPS certificates turned
  on for the tailnet (admin console, DNS page); Settings says so if they are off. The
  device must be logged in to the same tailnet. The Tailscale port (default 8443) and
  the local port Tailscale forwards to (default 7318) can be changed.
- **Local network.** Pick a port (default 7318). Devices on the same network open
  `http://<the Mac's address>:<port>/`. Plain HTTP: the device's token and everything
  shown travel unencrypted, so use it only on a network you trust. The macOS firewall,
  when on, may ask to allow incoming connections. A page served over plain HTTP is not
  a secure context, so the browser may refuse some things, such as copying to the
  clipboard from buttons.
- **My own proxy or tunnel.** Muster listens on `127.0.0.1:<port>`. Point your proxy
  or tunnel at it (WebSockets must pass through) and enter the address devices open,
  such as `https://muster.example.com`. It must be served at the root, not under a
  path. For example, with Caddy:

  ```
  muster.example.com {
      reverse_proxy 127.0.0.1:7318
  }
  ```

  or a named Cloudflare Tunnel whose service is `http://127.0.0.1:7318` (a quick
  tunnel's address changes every run, so the address in Settings would too).

## Trying it

1. In Muster on the Mac, open Settings → Remote access, pick how to serve it, and turn
   it on.
2. Click "Pair a device…" and scan the QR code with the tablet or phone camera.
3. On iPhone or iPad: Share → Add to Home Screen. On Android: menu → Install app (or Add
   to Home screen).

## Limits to expect

- **The Mac must stay awake.** A closed MacBook sleeps unless it is on power with an
  external display, or sleep is disabled (`sudo pmset -a disablesleep 1`). "Keep the Mac
  awake while agents are running" only covers running cards.
- **Only what Muster shows is available.** Sessions, terminals, notes and comments work.
  An editor or a browser preview of the project does not, except through a terminal card.
- **Terminal size is shared.** With the same card open on two devices the terminal takes
  the smaller size.
- **One port each.** Both the listener's port (default 7318) and the Tailscale port
  (default 8443; 443 leaves it out of the address) can be changed in Settings. Two
  Muster daemons (stable and dev) can both have remote access on when their ports
  differ.
