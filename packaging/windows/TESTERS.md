# Trying supersilvia on Windows

Thank you for testing. This build is early, and Windows is its newest and least tested system.
It is a folder that runs from wherever you put it: nothing is installed, and the build is not
signed, so Windows asks you to confirm the first start.

**This is an alpha.** Projects you save with it may not open in the next build: the file
format can still change without warning, and nothing converts old files. Keep anything you
care about as a render or a Snap as well.

Questions and news are on the supersilvia Discord, https://discord.gg/3RMcCnHbf. Bugs go in its
bug report channel, https://discord.gg/prRuJ6rvy.

**You need**

- 64-bit Windows 10 or 11 on an Intel or AMD processor (x64).
- A GPU with a **Direct3D 12** driver. Software rendering is refused.
- Microsoft's **Visual C++ Redistributable** (x64). Many PCs have it already, because games and
  other apps install it. If Windows says that `VCRUNTIME140.dll`, `VCRUNTIME140_1.dll` or
  `MSVCP140.dll` was not found, install it from Microsoft:
  https://aka.ms/vs/17/release/vc_redist.x64.exe

You do not need GStreamer or anything else: the folder carries the rest of what the app uses.

## Unpack it

1. Download `supersilvia-<version>-windows-x86_64.zip`. The build is not signed, so check that
   it is the one on the Releases page: run
   `Get-FileHash supersilvia-*-windows-x86_64.zip` in PowerShell, in the folder you downloaded it
   to, and compare the hash with that file's line in `SHA256SUMS.txt` from the same release.
   Capital and small letters are the same.
2. **Unpack the whole `.zip`**: right-click it, choose **Extract All…** and pick a folder. The
   app does not start from inside the `.zip`, because it needs the files beside it.
3. The app is `supersilvia\bin\supersilvia.exe` in the folder you picked. Keep it where it is,
   with the `lib` and `libexec` folders beside `bin`. For a shortcut, right-click it and choose
   **Send to ▸ Desktop (create shortcut)**; on Windows 11 that is under **Show more options**.

## The first launch

Double-click `supersilvia.exe`. Windows does not know the app, so **SmartScreen** may show a
blue box, *Windows protected your PC*. Click **More info**, then **Run anyway**. A new build may
ask again.

If supersilvia cannot start — there is no GPU it can use, or its window does not open — a box
says why and where its log is.

## If something is missing

supersilvia can say what your PC gives it, without opening a window. In File Explorer, open the
`bin` folder, right-click an empty part of it, choose **Open in Terminal** (on Windows 10, hold
Shift and choose **Open PowerShell window here**), and run:

```powershell
.\supersilvia.exe --check
```

The prompt comes back at once and the answer is printed after it. Press Enter when it is done.

- **PASS** — there.
- **WARN** — missing, and supersilvia runs without it, with one feature off: the line says which.
- **FAIL** — supersilvia cannot run until it is fixed.

The **hardware codec** line is the one that says whether video files can be recorded, rendered and
imported: all three use your GPU's video engine, and the line encodes a few frames to see that it
works, or says why it does not. The **GPU** line names the graphics card supersilvia
draws on, or every card it was offered and why each was refused. On a PC with two, it takes the
stronger one; **Edit ▸ Preferences… ▸ Performance ▸ Use GPU** picks another.

**Screen capture** offers the main monitor only.

If a camera, a microphone or Documents is refused, look in Windows' **Settings**, under privacy,
for the camera and the microphone, and in **Windows Security ▸ Virus & threat protection ▸
Ransomware protection**, whose *Controlled folder access* keeps apps it does not know out of
Documents.

## NDI and Spout

**Spout** needs nothing installed: supersilvia sends to and receives from other apps on the same
PC. To send or receive **NDI** video over the network, install NDI's free runtime from
[ndi.video](https://ndi.video), then restart supersilvia; `--check`'s **NDI® runtime** line says
whether it loads. supersilvia does not include the runtime, because NDI's licence has you
install it yourself.

NDI® is a registered trademark of Vizrt NDI AB. [https://ndi.video](https://ndi.video)

## Where your things are

Paste a path into File Explorer's address bar to open it.

| | |
| --- | --- |
| projects | `supersilvia` in your Documents folder, wherever Windows or OneDrive has put it, one folder each. **Edit ▸ Preferences… ▸ Files** shows it, opens it, and **Change…** picks another. A project saved somewhere else stays where you saved it |
| inside a project | `assets\` the media you imported, `renders\` your renders, `recordings\` your recordings, `snaps\` your Snaps, `cache\` the re-encoded copies of your clips (made again if you delete it), `.autosave\` unsaved changes (below) |
| preferences | `%APPDATA%\supersilvia\preferences.json`. Preferences ▸ Files opens it; edit it with supersilvia closed, since it writes its own copy while it runs. A file it cannot read is kept as `preferences.json.bad` |
| the log | `%LOCALAPPDATA%\supersilvia\logs\`: `supersilvia.log` for the run going on, `previous.log` for the one before. `--check` names it |

**If OneDrive backs up your Documents folder**, your projects are in OneDrive, and everything in
them uploads, renders and the clip cache included. To keep them out, choose a folder outside
Documents with **Preferences ▸ Files ▸ Change…**.

**Project ▸ Show project folder** opens the folder of the project you are in.

## If supersilvia closes unexpectedly

The next time it starts, it says so first — **supersilvia closed unexpectedly** — with the
reason its log gives, if it wrote one, and **Show log**, which shows that log in File Explorer.

While a project has unsaved changes, supersilvia writes them every 30 seconds into the
project's own `.autosave\` folder, and a real Save deletes it. The next time that project
opens — and supersilvia opens your last project when it starts — it asks whether to recover
the changes, saying how old they are. **Recover** puts them on screen, still unsaved, so save
to keep them; **Discard** throws them away. At most the last 30 seconds of work are lost.

## Sending a bug report

Choose **Help ▸ Report a problem…**. A small window asks **What's up?** — say what you did,
what you expected and what happened instead — and, if you like, your name or Discord handle.
Under that it shows what it adds by itself: the version, your Windows version and GPU, what
`--check` says, and the end of the log, and of the last run's log if that one closed
unexpectedly.

Press **Copy report**, then **Open the Discord bug channel** (https://discord.gg/prRuJ6rvy) and
paste it in a new thread, one thread a bug. **Open a GitHub issue** is the other place to paste
it.

If supersilvia cannot start at all, send what `--check` prints and the files in
`%LOCALAPPDATA%\supersilvia\logs\` instead.

## Removing it

Delete the folder you unpacked. To remove what it saved too, delete `%APPDATA%\supersilvia\`,
`%LOCALAPPDATA%\supersilvia\` and — only if you do not want your projects, renders and Snaps —
the `supersilvia` folder in Documents, or the projects folder Preferences ▸ Files names if you
changed it.
