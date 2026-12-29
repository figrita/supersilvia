# Running supersilvia as an installation

For an artist setting up a work, and for the technician who looks after it. You need no other page of
these documents.

- [What an installation is](#what-an-installation-is)
- [Setting one up](#setting-one-up)
- [The same from a terminal](#the-same-from-a-terminal)
- [The computer: Linux](#linux), [Windows](#windows), [macOS](#macos)
- [Controlling it from another program](#controlling-it-from-another-program)
- [When the screen is dark](#when-the-screen-is-dark)
- [Testing it before the opening](#testing-it-before-the-opening)
- [What has not been tried](#what-has-not-been-tried)

## What an installation is

A computer is switched on, and the show comes up on its projector with nobody at the keyboard. It stays
there.

- There is only the picture: no menu, no cursor, no message, no question.
- If the show crashes or hangs, it is started again by itself. Usually that takes a few seconds. One that
  keeps failing is tried again every minute.
- Nothing is saved. Whatever visitors change with a knob or a sensor lasts until the show starts again.
- A missing camera, sound input or file does not stop it. The log says what is missing. A camera or a
  sound input is used again as soon as it is plugged in.
- **Escape held for three seconds** leaves.

supersilvia does its part. The computer has to do the rest: sign in by itself, stay awake, and keep its
own messages off the screen. That is what the pages for each system below are about.

**Anybody who can reach the keyboard can use the computer.** Escape leaves the show, and the computer is
signed in. Lock the keyboard, the mouse and the computer away.

## Setting one up

Do this on the computer the show will run on, with its projectors, cameras and sensors plugged in. You
can prepare the project at home, and check it again on site.

1. **Sign in as the person the show will run as.** Settings and permissions belong to that person.
2. **Copy the whole project folder to this computer**, to its own drive and not a network one.
3. **Open the project, and make it look right.** Put the picture on the Main Mixer, and save. The show
   is the project as it was last saved.
4. **A timeline needs *Play on open* and *Loop***, or it stands still or stops at its end.
5. Open **Project ▸ Run as installation…**
   - **Screens**: a row for each display. Choose what it shows: the mix, an Output, or nothing. With
     nothing chosen, the mix goes on the display the show opens on. A display that was set up and is
     not plugged in says *Not here*.
   - **Inputs**: the cameras, sound inputs and controllers the project uses, and whether each is there.
     A sound interface with too few channels for the project says *Not here* too. **Look again** after plugging one in.
   - **Timelines that stop**: any that will not go on by themselves.
   - **Start when this computer starts**: turn it on. This is this computer's setting, and is not saved
     with the project. One project can start with the computer.
   - **Restart every day at**: a time the room is closed. The show goes dark for a few seconds. It is
     off at first, and worth turning on for a show of weeks.
   - **Let other programs control the show over OSC**: leave it off unless you need it. See
     [below](#controlling-it-from-another-program).
6. Save the project.
7. Press **Try it**. The editor closes and the show starts. Watch it for a while. If the system asks to
   allow the camera or the microphone, allow it: nobody will be there to answer later.
8. **Hold Escape for three seconds** to come back.
9. Set the computer up as its section below says.
10. **Switch the computer off and on, and touch nothing.** The show has to come up. Then pull the power
    plug while it runs, and put it back. This last test finds what the others miss.

**After updating supersilvia**, open the project, look at it, and turn *Start when this computer starts*
off and on. The computer starts the file supersilvia was in when you turned it on, and a new download
often has a new name.

**Do not move or rename the project folder** or supersilvia afterwards, for the same reason.

## The same from a terminal

```sh
supersilvia --kiosk friday/                      # show the project in the folder friday
supersilvia --kiosk --restart-at 04:00 friday/   # and start it afresh every day at four in the morning
```

For the AppImage, put its file name in place of `supersilvia`. On a Mac it is
`/Applications/supersilvia.app/Contents/MacOS/supersilvia`, and on Windows `supersilvia.exe` in the
`bin` folder of the download.

The screens come from the project. `--restart-at` wins over the time saved in it. Only one installation
runs on a computer at a time.

## Linux

Use **GNOME** or **KDE Plasma** in a **Wayland** session. Under X11 only one screen is shown. The names of
the settings below move a little between versions.

**Before anything else**, run the AppImage once with `--check`. If it says something about FUSE, install
the `fuse3` package: an AppImage that needs `--appimage-extract-and-run` cannot start with the computer.
A Flatpak cannot either, from inside supersilvia.

*Start when this computer starts* writes `~/.config/autostart/supersilvia-installation.desktop`.

### GNOME

| | Where |
| --- | --- |
| Signing in | Settings ▸ System ▸ Users ▸ Unlock…, then **Automatic Login**. In older versions Users is straight in Settings |
| The screen going off | Settings ▸ Power ▸ Power Saving Options ▸ **Screen Blank**: off, or never |
| Sleep | Settings ▸ Power ▸ Power Saving Options ▸ **Automatic Suspend**: off |
| The lock | Settings ▸ Privacy & Security ▸ Screen Lock ▸ **Automatic Screen Lock**: off |
| Notifications | Settings ▸ Notifications ▸ **Do Not Disturb**: on |
| Updates | Software ▸ the menu ▸ Update Preferences: automatic updates off |

If the network asks for a password after signing in by itself, open that network's settings and make it
available to all users.

### KDE Plasma

| | Where, in System Settings |
| --- | --- |
| Signing in | **Login Screen**: sign in automatically, as this person, with the *Plasma (Wayland)* session. In versions before 6.6 it is under Colors & Themes ▸ Login Screen (SDDM) ▸ Behavior… Restart to see that it works: some versions show the login screen all the same |
| The screen going off, sleep | **Power Management**: *Turn off screen* to never, and *when inactive* to **Do nothing** |
| The lock | **Screen Locking**: lock automatically to never, and not after waking up |
| Notifications | **Notifications**: *Enable while a fullscreen application is focused*, under Do Not Disturb |
| Updates | **Software Update**: by hand |
| Other programs | **Desktop Session**: start with an empty session, so nothing comes back over the show |

### cage

[cage](https://github.com/cage-kiosk/cage) shows one program and no desktop, so there are no notifications
and no lock to switch off. It is for somebody at home in a terminal. It does not read the autostart folder,
so leave *Start when this computer starts* off. Follow cage's own page on
[starting it on boot](https://github.com/cage-kiosk/cage/wiki/Starting-Cage-on-boot-with-systemd), with this
line in its service, and paths of your own:

```ini
ExecStart=/usr/bin/cage -- /opt/supersilvia.AppImage --kiosk /home/show/friday
```

- That page's service starts cage again whenever it ends, so Escape does not leave for good. Use
  `systemctl stop` with the service's name.
- cage cannot be asked to keep the screen on. `supersilvia.log` says so, and it is no fault.
- The person it runs as may need to be in the `video`, `render`, `audio` and `input` groups.

### Permissions, updates and logs

Linux does not ask before a program uses a camera or a microphone. **A screen capture does ask, at every
start**, so do not use one in an installation.

Turn off your distribution's own automatic updates too, if it has any: on Ubuntu, `unattended-upgrades`.
Update by hand, when somebody is there to look at the show afterwards.

The logs are in `~/.local/share/supersilvia/logs/`.

## Windows

Windows 11. *Start when this computer starts* adds *supersilvia* to the programs Windows starts for this
person, which **Settings ▸ Apps ▸ Startup** lists. It has to be on there too.

**Signing in.** Use an account made for the show, on this computer only (a *local account*), with nothing
private in it. Then either:

- Microsoft's own [Autologon](https://learn.microsoft.com/en-us/sysinternals/downloads/autologon): run it,
  type the account's password, and press Enable. It does not check the password, so restart to see.
- Or press Windows+R, type `netplwiz`, and untick *Users must enter a user name and password to use this
  computer*. If that tick is missing, first turn off *only allow Windows Hello sign-in for Microsoft
  accounts on this device* in Settings ▸ Accounts ▸ Sign-in options.

Somebody with administrator rights can read a password kept this way. Use one that opens nothing else.

| | Where, in Settings |
| --- | --- |
| The screen going off, sleep | System ▸ Power & battery (or Power) ▸ **Screen, sleep, & hibernate timeouts**: everything to Never |
| Notifications | System ▸ **Notifications**: off, at the top. Untick the suggestions and tips under *Additional settings* |
| Updates | **Windows Update** ▸ Pause updates, for up to 35 days. Then Advanced options ▸ **Active hours**, by hand, over the opening hours: up to 18 hours |
| The camera | Privacy & security ▸ Camera: *Camera access*, and *Let desktop apps access your camera* |
| The microphone | Privacy & security ▸ Microphone: the same two |

**Windows will update and restart in the end**, whatever is set. That is why signing in and starting have
to work by themselves. Somebody should let it update every month, and look at the show afterwards. An
organization's own computers may be updated by its IT department: ask them.

A command line Windows starts can be 260 characters at most. If supersilvia says the paths are too long,
move the project somewhere shorter, such as `C:\show\friday`.

The logs are in `%LOCALAPPDATA%\supersilvia\logs\`: paste that into the Explorer's address bar.

## macOS

**Move supersilvia to the Applications folder first**, and open it from there. macOS runs an app in the
Downloads folder from a temporary copy, which cannot be started again later.

*Start when this computer starts* puts a file in `~/Library/LaunchAgents`. macOS may say that supersilvia
can run in the background. That is this, and it has to stay on, in System Settings ▸ General ▸ **Login
Items & Extensions**.

| | Where, in System Settings |
| --- | --- |
| Signing in | Users & Groups ▸ **Automatically log in as**. It cannot be chosen while FileVault is on (Privacy & Security ▸ FileVault), or for an account that signs in with its Apple Account password |
| After a power cut | Energy ▸ **Start up automatically after a power failure**. On some newer desktop Macs it is *Start up when power is connected* |
| Sleep | Energy ▸ **Prevent automatic sleeping when the display is off**. On a laptop, Battery ▸ Options |
| The screen going off | Lock Screen ▸ **Turn display off … when inactive**: Never, and the screen saver too |
| Notifications | Control Center in the menu bar ▸ Focus ▸ **Do Not Disturb** |
| Updates | General ▸ Software Update ▸ the ⓘ beside Automatic Updates: *Install macOS updates* off |
| Camera, microphone | Privacy & Security ▸ **Camera**, and **Microphone**: supersilvia on |

**FileVault encrypts the drive.** With it off, anybody who takes the computer can read what is on it. Keep
nothing private there.

**macOS asks once for the camera and once for the microphone**, when the show first uses them. *Try it* is
the time to answer. A question that comes up during the show stays on the screen until somebody does.

The logs are in `~/Library/Application Support/supersilvia/logs/`: in the Finder, Go ▸ Go to Folder….

## Controlling it from another program

A show controller, or anything that sends OSC (TouchOSC, QLab, Max, TouchDesigner), can ask five things of
the show. Turn on *Let other programs control the show over OSC* in the project's *Run as installation…*
window, and save.

| Send | It does |
| --- | --- |
| `/supersilvia/blackout` `1` | goes black. `0` brings the picture back |
| `/supersilvia/freeze` `1` | holds the picture still. `0` lets it go on |
| `/supersilvia/workspace` `NAME` | puts that workspace on the mix. The name is the one on its tab, letter for letter |
| `/supersilvia/restart` | starts the show afresh. Not in its first ten seconds |
| `/supersilvia/ping` | answers `/supersilvia/pong`, with the version and how many seconds the show has run |

They go to **port 9000** of the computer the show runs on, by UDP. The port is in Preferences ▸ Editing. At
first the show hears only this computer: to send from another, tick *Take OSC from other devices on the
network* there, and let supersilvia through the computer's firewall.

**OSC has no password.** Anybody on that network can send these. Use a network of the show's own, and never
the visitors' Wi-Fi. They cannot open a file or change the project.

Blackout and Freeze are forgotten when the show starts again.

## When the screen is dark

In this order:

1. **The projector.** Is it on, and on the right input? Does it show the computer's own desktop when you
   leave the show?
2. **Blackout.** Has the show controller sent it? Send `/supersilvia/blackout` `0`.
3. **Wait two minutes.** A show that failed several times is tried again once a minute.
4. **Is the computer at its sign-in screen?** Then signing in by itself is what broke. A changed password
   does that, and so can an update.
5. **Is the desktop there, and no show?** Then it did not start. Open the project and look whether
   *Start when this computer starts* is on. Was supersilvia or the project moved, renamed or updated?
6. **Is the show there, and black?** Hold Escape for three seconds, and open the project. A timeline that
   does not play on open stands on its first frame, and that may be black. Or nothing is on the mixer. Or
   a camera or a film is missing.
7. **Read the logs**, in the folder named in the system's section above.

| File | What it says |
| --- | --- |
| `kiosk.log` | every start, what ended the run before it, and why |
| `supersilvia.log` | the show that is running: missing files, cameras, sound inputs and displays |
| `previous.log` | the show before it |

| `kiosk.log` says | It means |
| --- | --- |
| `waiting for …` | the project's folder is not there: moved, or on a drive that is not plugged in |
| `the show ended: …` | it crashed. The line `it said: …` after it is the reason, where there is one |
| `the show stopped answering, and was stopped` | it hung, or its projector was switched off, which costs one restart |
| `the show was left` | somebody held Escape |
| nothing new since the computer started | supersilvia was never started: see 4 and 5 |

If it keeps happening, send all three files with
[a bug report](https://github.com/figrita/supersilvia/issues). They name your files and folders, so read
them first.

## Testing it before the opening

**Let it run for a week on the real computer**, with the real projectors, cameras and sensors, before
anybody depends on it. `scripts/soak/soak.py`, in supersilvia's source, does the watching. It needs
[Python](https://www.python.org/) 3.9 or newer, and runs on Linux and Windows. Leave any show that is
running first, and then:

```sh
python3 soak.py --app ./supersilvia.AppImage friday/              # seven days
python3 soak.py --app ./supersilvia.AppImage friday/ --kills 50   # and then ends the show 50 times
```

On Windows, `py soak.py --app bin\supersilvia.exe friday`.

It starts the show, and every minute writes down the memory, graphics memory, open files and threads it
uses, into `soak.csv`. At the end it says **PASS**, **FAIL** or that it ran too short to say. A show
passes if nothing it uses keeps growing after the first hour, it never went down by itself, and it came
back each time it was ended. `python3 soak.py --help` has the exact rule. If the power goes, the file is
still there: `python3 soak.py --judge soak.csv` gives the verdict on it.

It cannot see the picture. Do these by hand, and look:

- Unplug each camera, sound interface and sensor, and plug it in again.
- Switch each projector off and on, and pull its cable.
- Pull the computer's power plug, also while it is starting.

## What has not been tried

supersilvia is an alpha, and this part of it is new. As far as we know nobody has run it for weeks.

- **The seven-day test has not been run**, on any system.
- **Windows and macOS**: the show and the starting with the computer are built and not tried on a real one.
  On Windows the startup entry was written and read back under Wine alone.
- **GNOME, KDE Plasma and cage**: the show has run in a plain Wayland session of another kind. The startup
  entry was read rightly by the two programs that GNOME and KDE start such entries with. No computer has
  been switched on to see the show come up.
- **The settings above** are from each system's own documentation, read in December 2026, and from its
  users' where it has none. They were not all clicked through.
- **The soak test** has run on Linux, for minutes. On Windows it has not run.

If you try one of these, [tell us](https://github.com/figrita/supersilvia/issues), whichever way it goes.
