# Native runner services

The runner is an OS service on Linux, macOS and Windows. The desktop, tray and
automatic startup all control that same runner. No second inference process is
started inside the desktop app.

On first opening, choose **Install runner service**. The operating system asks
for administrator authorization to register its service. This does not start
inference or enable startup before login. Start and Stop then work directly from
the app and tray, without a terminal or administrator password. **Start runner
with app** only starts the already installed service; it never installs one.

| Platform | Service manager | Runner identity | Ordinary controls | Before-login preference |
| --- | --- | --- | --- | --- |
| Linux | systemd | Your normal user | Scoped PolicyKit permissions from setup | No additional administrator approval |
| macOS | launchd system daemon | Your normal user | Owner-only socket activation and private control socket | No additional administrator approval |
| Windows | Service Control Manager | Dedicated passwordless virtual service account | Owner-scoped service permissions and authenticated local named pipe | Windows UAC when changing the startup type |

Windows uses the operating system's real configuration authorization: permission
to change a service startup type also permits changing its executable and
account. The app does not give those broader permissions to normal Start/Stop.
It does not store your password or configure a personal account password for
the runner.

**Runner before login** is off initially. Enabling it sets the future boot
preference and coordinates the desktop startup switches. Changing it leaves the
current runner running or stopped as it was. An already active runner is reused
when the desktop opens. Closing to the tray keeps it running; **Quit Llama Deck**
stops the whole runner and exits. Explicit Stop also terminates the service
process instead of leaving an idle inference manager.

The Settings **Danger zone** removes the service through the native OS approval
dialog. Models, downloads, settings and source files are preserved. The app then
shows setup again. Cancelling authorization keeps the installed service.

Use persistent application paths and keep the configured model folders available.
On Linux use the native package or a persistent source checkout with systemd and
PolicyKit. On macOS install the app in Applications. Setup stages a verified
private copy of its executable and bundled runtime so launchd can also run a
source build from Desktop or Documents without inheriting the GUI's privacy
grants. Normal Start refreshes that copy after a stopped source rebuild, without
changing system registration. It keeps at most two runtime generations and
never copies models. Selected model folders still follow macOS privacy rules.
Windows grants its dedicated
service account the read access needed for selected model folders and write
access for app data; personal EFS encryption and mapped network drives can still
prevent service access. A locked encrypted system disk must be unlocked before
any service can use it.

For source development, stop the runner in the app before rebuilding. Reopen
the rebuilt desktop and use **Start runner**. Setup repair, when needed after a
path change, is available from the app; routine development does not require a
separate service command.
