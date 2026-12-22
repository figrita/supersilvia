# Trying supersilvia on Linux

Thank you for testing. This build is early. It is one file, an AppImage, that runs without
being installed and changes nothing on your system. It carries the media framework it plays and
records with. The one thing it takes from your system is your GPU's drivers: most desktops have
them already, the few that need adding are below, and `--check` tells you whether any is
missing.

**This is an alpha.** Projects you save with it may not open in the next build: the file
format can still change without warning, and nothing converts old files. Keep anything you
care about as a render or a Snap as well.

Questions and news are on the supersilvia Discord, https://discord.gg/3RMcCnHbf. Bugs go in its
bug report channel, https://discord.gg/prRuJ6rvy.

**You need**

- A 64-bit PC (x86_64).
- A distribution from 2022 or later: **Ubuntu 22.04**, **Debian 12**, **Linux Mint 21**, or
  anything newer, **Fedora**, **Arch** or **openSUSE Tumbleweed**. The AppImage needs glibc
  2.35, and nothing else about the distribution's version matters.
- A GPU with a **Vulkan** driver: Intel or AMD with Mesa, which your distribution installs.
  Software rendering is refused.
- A **Wayland** session — KDE Plasma or GNOME, which most distributions default to — for the
  pop-out and fullscreen picture windows. Under X11 the editor opens but those windows do not.

## Your GPU's drivers

supersilvia draws with your GPU's Vulkan driver, and records, renders video and imports video
files on your GPU's video engine. Desktops install the first. Some leave the second out, and
then `--check`'s **hardware codec** line warns: install it as below. If that line passes, there
is nothing to install.

**Ubuntu 22.04 and later, Linux Mint 21 and later, Debian 12 and 13:**

```sh
sudo apt install mesa-vulkan-drivers mesa-va-drivers     # AMD, and Intel's Vulkan
sudo apt install intel-media-va-driver-non-free          # Intel
```

The Intel one is outside the repositories a new system starts with:

- **Ubuntu:** enable *multiverse* first, with `sudo add-apt-repository multiverse`.
- **Debian:** enable *non-free* first. It is not the *non-free-firmware* that the installer
  turns on. Add the word `non-free` after `main` in `/etc/apt/sources.list` (or on the
  `Components:` lines of `/etc/apt/sources.list.d/debian.sources`), then run `sudo apt update`.

**Fedora** leaves H.264 and HEVC out of its video drivers. Enable
[RPM Fusion](https://rpmfusion.org/Configuration), free and nonfree, then:

```sh
sudo dnf swap mesa-va-drivers mesa-va-drivers-freeworld    # AMD
sudo dnf install intel-media-driver                        # Intel
```

**Arch:**

```sh
sudo pacman -S vulkan-intel intel-media-driver   # Intel
sudo pacman -S vulkan-radeon                     # AMD
```

**openSUSE Tumbleweed:**

```sh
sudo zypper install libvulkan_intel intel-media-driver   # Intel
```

On AMD, openSUSE's own Mesa leaves H.264 and HEVC out, and the
[Packman](https://en.opensuse.org/Additional_package_repositories#Packman) repository's has them.

**Linux Mint** usually runs an X11 session, where the editor opens but the pop-out and
fullscreen picture windows do not. The login screen also offers Cinnamon on Wayland, which Mint
22 calls experimental. supersilvia has not been tried on Mint, in either session.

**Steam Deck:** supersilvia needs nothing installed there now, so it may run in Desktop Mode, but
it has not been tried on one. If you have a Deck, `--check`'s output from it is very welcome.

**NVIDIA** has had less testing than Intel. supersilvia renders on the strongest GPU the machine has — a discrete
card, NVIDIA or AMD, before an integrated one — so a machine with an NVIDIA card renders on it
by default. To render on another GPU, choose it in Preferences ▸ Performance ▸ Use GPU and
press Restart to apply, or start it with `SUPERSILVIA_ADAPTER` in front of the command (below),
which wins over the preference: `SUPERSILVIA_ADAPTER=integrated` for the integrated GPU, or a
piece of a GPU's name, such as `intel`, `radeon` or `nvidia`. On a virtual machine with no GPU,
tick Allow a software GPU there, or set `SUPERSILVIA_SOFTWARE_GPU=1`. `--check` names the GPU
it picked. Install NVIDIA's own driver from your distribution, which brings Vulkan and the NVENC codecs with it.

## Run it

1. Download `supersilvia-<version>-linux-x86_64.AppImage`. To check that it arrived whole,
   download `SHA256SUMS.txt` from the same release into the same folder and run
   `sha256sum --check --ignore-missing SHA256SUMS.txt`, which should say **OK**.
2. Make it executable — in a terminal in the folder you downloaded it to:

   ```sh
   chmod +x supersilvia-*-linux-x86_64.AppImage
   ```

   or in the file manager: right-click it, **Properties ▸ Permissions ▸ Allow executing as a
   program**.
3. **Run the check first:**

   ```sh
   ./supersilvia-*-linux-x86_64.AppImage --check
   ```

4. Then open it by double-clicking, or from the terminal without `--check`.

If supersilvia cannot start — there is no GPU it can use, or its window does not open — a box
says why and where its log is. The box needs `zenity` (GNOME has it) or `kdialog` (KDE has
it); without either, only the terminal and the log say it.

If it prints a line about **FUSE** and stops, install the `fuse3` package, or run it without
FUSE by adding `--appimage-extract-and-run` straight after the file name
(`./supersilvia-*-linux-x86_64.AppImage --appimage-extract-and-run --check`).

## What `--check` says

It asks your system everything supersilvia uses, without opening a window, and prints a line
for each. On a machine with an Intel GPU and its driver, it starts like this:

```
supersilvia 0.9.0-alpha.6 --check

  PASS  GStreamer         1.28.7
  PASS  pipelines         all 17
  PASS  video import      all 6
  PASS  PNG and JPEG      all 3
  PASS  Text node         textoverlay
  PASS  cameras           all 2
  PASS  microphones       pulsesrc
  PASS  screen capture    pipewiresrc
  PASS  zero-copy video   vapostproc
  PASS  clip formats      all 24
  PASS  hardware codec    h264: vah264enc and vah264dec
  PASS  GPU               Intel(R) Graphics (RPL-S) (8086:a780, IntegratedGpu, Intel open-source Mesa driver …, Vulkan)
  PASS  session           Wayland
  ...
```

- **PASS** — there.
- **WARN** — missing, and supersilvia runs without it, with one feature off: the line says
  which, and what it wants.
- **FAIL** — supersilvia cannot run until it is fixed. The check then exits with 1.

The lines that matter most:

| line | what it means |
| --- | --- |
| **GStreamer**, **pipelines** | the media framework and the elements every picture goes through. The AppImage carries them, so a FAIL here is a bug worth reporting |
| **hardware codec** | recording, rendering to a video and importing a video file encode on your GPU's video engine, through VA-API or NVIDIA's NVENC, and this line encodes a few frames to see that it works. A WARN means none of the three do, and says why: *nothing for this GPU or its driver* is a video driver that is missing (above), and *the driver refuses it* an encoder that is there and does not run. PNG sequences and GIFs still render |
| **zero-copy video** | clips drawn straight from an Intel or AMD GPU's video engine. A WARN is that same missing video driver, or an NVIDIA GPU, where clips play all the same |
| **cameras**, **microphones**, **screen capture** | the Main Input's three kinds of source |
| **GPU** | the graphics card supersilvia draws on, or every card it was offered and why each was refused |
| **session** | Wayland, or what X11 costs |
| **media libraries** | the sound, screen capture and video driver libraries every desktop has: a WARN names the one that is missing and what is off without it |
| **Vulkan loader**, **window libraries** | libraries opened while running rather than at start |
| **NDI® runtime** | only needed for NDI, below |

Paste the whole output into a bug report.

If the AppImage will not start at all — not even `--check` — the terminal says which library
it could not find. It needs ALSA (`libasound`), udev (`libudev`) and glibc 2.35 or newer, all
of which a desktop has.

## NDI

To send or receive NDI video, get the free **NDI SDK for Linux** from
[ndi.video](https://ndi.video), which carries the runtime, and copy its `libndi.so.6` into
`/usr/local/lib` or `/usr/lib64` (as root), keeping the name `libndi.so.6` — a symbolic link
to the versioned file is fine. Then restart supersilvia; `--check`'s **NDI® runtime** line
says whether it loads. supersilvia does not include the runtime, because NDI's licence has you
install it yourself. NDI finds other machines through Avahi, which most desktops run.

NDI® is a registered trademark of Vizrt NDI AB. [https://ndi.video](https://ndi.video)

## Where your things are

| | |
| --- | --- |
| projects | `~/Documents/supersilvia/`, one folder each — your desktop's documents folder, by whatever name it has in your language. **Edit ▸ Preferences… ▸ Files** shows it, opens it, and **Change…** picks another. A project saved somewhere else stays where you saved it |
| inside a project | `assets/` the media you imported, `renders/` your renders, `snaps/` your Snaps, `cache/` the re-encoded copies of your clips (made again if you delete it), `.autosave/` unsaved changes (below) |
| preferences | `~/.config/supersilvia/preferences.json`. Preferences ▸ Files opens it; edit it with supersilvia closed, since it writes its own copy while it runs. A file it cannot read is kept as `preferences.json.bad` |
| the log | `~/.local/share/supersilvia/logs/`: `supersilvia.log` for the run going on, `previous.log` for the one before. `--check` names it |
| the list of media plugins | `~/.cache/supersilvia/gstreamer.bin`, made again if you delete it |

**Project ▸ Show project folder** opens the folder of the project you are in. After a Snap or
a render, the note at the foot of the window that says where it went has a **Show** that
opens the folder with the file in it. The **file** line at the foot of the Status box's Project section
(Preferences ▸ Performance ▸ Show the Status box) keeps a **▸ show** that does the same.

## If supersilvia closes unexpectedly

The next time it starts, it says so first — **supersilvia closed unexpectedly** — with the
reason its log gives, if it wrote one, and **Show log**, which opens the folder with that log
selected.

While a project has unsaved changes, supersilvia writes them every 30 seconds into the
project's own `.autosave/` folder, and a real Save deletes it. The next time that project
opens — and supersilvia opens your last project when it starts — it asks whether to recover
the changes, saying how old they are. **Recover** puts them on screen, still unsaved, so save
to keep them; **Discard** throws them away. At most the last 30 seconds of work are lost.

## Sending a bug report

Choose **Help ▸ Report a problem…**. A small window asks **What's up?** — say what you did,
what you expected and what happened instead — and, if you like, your name or Discord handle. Under that it shows what it adds by itself: the
version, your distribution, desktop and GPU, what `--check` says, and the end of the log, and
of the last run's log if that one closed unexpectedly.

Press **Copy report**, then **Open the Discord bug channel**
(https://discord.gg/prRuJ6rvy) and paste it in a new thread, one thread a bug. **Open a
GitHub issue** is the other place to paste it.

If supersilvia cannot start at all, send the output of `--check` and the log from
`~/.local/share/supersilvia/logs/` instead.

If it crashed, the log says the most. On a system with `systemd-coredump`,
`coredumpctl list supersilvia` shows the crash and `coredumpctl info supersilvia` its details.

## Removing it

Delete the AppImage. Nothing else was installed. To remove what it saved too, delete
`~/.config/supersilvia/`, `~/.local/share/supersilvia/`, `~/.cache/supersilvia/` and — only if you do not want your
projects, renders and Snaps —
`~/Documents/supersilvia/`, or the projects folder Preferences ▸ Files names if you changed it.
Any drivers you installed above are ordinary system packages other apps use as well; leave them.
