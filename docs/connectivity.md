# Connectivity

Connectivity pairs computers, laptops, and tablets running Meridian on the same
local network or tailnet for encrypted file, folder, and link sharing, clipboard
sync, and session [streaming](streaming.md).

Connectivity is off by default so no network port opens until you turn it on in
Settings > Connectivity or from the Connectivity tile in the Control Center.

## Enabling and discovery

Turning on **Enable Connectivity** starts the `meridian-connect` user service
(`meridian-connect.service`, disabled by default). It listens on TCP port
`47992` and advertises `_meridian-connect._tcp.local.` over mDNS on UDP port
`5353` so nearby Meridian devices appear automatically. Devices on a tailnet
connect over their Tailscale addresses when reachable.

Settings > Connectivity shows the device name announced to peers (your system
host name unless overridden), the local and Tailscale addresses, and discovery
status with a refresh button.

## Pairing devices

Pairing uses a single-use six-digit SPAKE2 code over a Noise XX encrypted
channel and exchanges long-term public keys; a failed attempt invalidates the
code so retrying generates a new one. All pairing prompts and controls live in
Settings > Connectivity. The paired device store is shared between Connectivity
and [Streaming](streaming.md), so a device paired once works for file sharing,
clipboard sync, and session streaming.

- **Nearby devices**: pick a discovered device on Settings > Connectivity to
  request pairing, approve the prompt on the target device, and enter the fresh
  six-digit code shown there.
- **Connect Manually**: enter a peer's IP address or host name and port
  (default `47992`) to request a pairing code across subnets or over Tailscale.

Selecting a paired device on Settings > Connectivity opens its per-device
capabilities subpage, where you set its file sharing policy, clipboard
direction, streaming permission, per-device streaming options, or forget the
device.

## File, folder, and link sharing

Paired devices can send files, folders, and web links to one another:

- **Per-device policy**: choose **Ask**, **Auto-Accept**, or **Off** for each
  paired device on its subpage or under Settings > Connectivity > File Sharing.
- **Destination folder**: received files and folders are saved under
  `~/Downloads/Meridian` by default and can be changed under Settings >
  Connectivity > File Sharing.
- **Sending**: drag files, folders, or links onto the top-center Connectivity
  Shelf, pick files from the shelf, or use an app's Send to Device action.

Active Connectivity file and folder transfers also appear in the dock's
**Transfers** applet alongside local file operations.

## Clipboard sync

Clipboard sync is configured per device (**Off**, **Send**, **Receive**, or
**Both**) on the device subpage or under Settings > Connectivity > Clipboard.

- Sync is loop-guarded so incoming clipboard updates are never echoed back to
  the sender, and password or concealed entries are skipped.
- PNG image sync is enabled by default with a configurable maximum size (16 MiB
  by default, adjustable from 1 to 64 MiB), or restricted to text only.
- Clipboard sync pauses automatically while the session is locked.

## The Connectivity Shelf

The **Connectivity Shelf** is a frosted glass drop target and transfer tray
anchored at the top center of the display. Connectivity adds no permanent icon
to the top panel; interactions live on the shelf, in the Control Center, and in
the dock's Transfers applet.

The shelf opens when:

- you drag files, folders, or links to the top center of the screen;
- you rest the pointer on the top-center edge (configurable hover reveal and
  dwell delay, 250 ms by default, under Settings > Connectivity > Shelf);
- an incoming file, folder, or link arrives (while **Show Automatically** is
  on);
- you swipe down from the top edge on a touchscreen (over a fullscreen window,
  a first swipe reveals the panel and a second swipe opens the shelf);
- you select **Open Shelf** on the Connectivity page of the Control Center.

From the shelf you can drop items onto a peer tile to send them, accept or deny
pending incoming transfers, monitor progress, or open received items.

## Control Center integration

The **Connectivity** tile is placed automatically on default Control Center
layouts (or when Connectivity is first enabled). Clicking its icon toggles
Connectivity on or off; clicking the tile body opens its subpage listing online
paired peers along with **Open Shelf** and **Open Settings**.

## Streaming

Session streaming shares the same paired devices and lives under Settings >
Connectivity > Streaming (also opened by `meridian-settings streaming`). The
subpage is shown when `meridian-stream` is installed; see
[Streaming](streaming.md).
