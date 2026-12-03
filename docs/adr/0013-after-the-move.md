# ADR 0013: After the Move, Wi-Fi, the default browser and touchpad settings

Status: accepted, 2026-12-03.

## Context

Maximus asked for a brief after a Move with what's left to do, including apps that need
signing in with a button to open each; Wi-Fi networks, off unless turned on; the default
browser; and not startup apps. He asked whether pointer settings can be told apart, since
speed differs per device and scroll direction only applies to touchpads.

## Decision

### The brief

- When a Move finishes, `brief.json` keeps its Timeline entry. The brief is worked out from
  that entry when it's asked for: catalog apps the Move installed that list `sign_in`
  (Discord, Slack, Steam, ...) with an **Open** button; steps that failed (sync tries them
  again); and on macOS and Windows a reminder to sign out and back in when settings changed.
- Sign-ins never travel. A session token is the most valuable thing on a computer, and most
  apps tie it to the device anyway.
- The default browser is on the list whenever this computer needs the person to confirm it,
  not only after a Move.
- Each task can be marked done; closing the list marks them all. The Move's Finish screen
  shows the list, and the Overview shows it until it's empty.
- Opening an app uses the copy the scan finds: `open` on its `.app` bundle, `gtk-launch` on
  its `.desktop` file (or `flatpak run`), and on Windows its Start menu entry from
  `Get-StartApps` through `shell:AppsFolder`. Only catalog apps can be opened.

### Wi-Fi networks

- My Setup lists saved networks by name, marked sensitive: off until each is turned on, and
  never picked by "Sync all". The password is read only when one is turned on (a Mac shows
  its keychain prompt for it), and travels end-to-end encrypted like an SSH key.
- Open networks and WPA2/WPA3 Personal only. Networks that sign in with an account (802.1X)
  and WEP are refused with that reason.
- A network the computer already knows is left as it is. Removing the item forgets nothing;
  undo forgets a network the step added.
- macOS `networksetup`, Windows `netsh wlan add profile ... user=current`, Linux `nmcli`.

### Default browser

- `browser:default` names the browser by a key in one table (bundle id, Windows ProgId and
  registered name, Linux `.desktop` files). The step waits until that browser is installed
  here; apps install earlier in the same run.
- Linux sets it with `xdg-settings`. macOS confirms any change with its own prompt, and
  Windows only allows it in Settings (the choice is hash-protected), so there the step changes
  nothing in the background and the brief asks instead: "Set as default" brings up the macOS
  prompt, "Open Settings" opens that browser's page in Settings > Default apps.

### Touchpad and mouse

No hardware detection is needed to keep them apart: each OS stores touchpad settings apart
from mouse settings already (`com.apple.trackpad.*` vs `com.apple.mouse.*`,
`org.gnome.desktop.peripherals.touchpad` vs `.mouse`, Windows `PrecisionTouchPad`).

- Carried: touchpad natural scrolling and tap to click (macOS, GNOME), and touchpad speed,
  only between computers on the same OS since each OS uses its own scale. On Linux, where
  udev says whether there's a touchpad (`ID_INPUT_TOUCHPAD`), touchpad settings are neither
  offered nor applied without one. On macOS and Windows they're written anyway: that's
  harmless and they apply once a trackpad is connected.
- Not carried: mouse speed, which depends on each mouse's DPI; mouse scroll direction, which
  macOS ties to the trackpad's switch and Windows keeps per device in the machine registry;
  Windows touchpad settings, which are per driver and need a sign-out (not verified yet).
- Not carried, as asked: startup apps.

## Not verified on real machines yet

These were written from documentation and tested with a fake shell: Wi-Fi on all three
systems (macOS may ask for an admin password to add a network), the macOS default browser
prompt through JavaScript for Automation, and the Windows Settings link.
