# Provider startup and lifecycle

Opening hStudio does not install a service or request administrator approval.
The desktop starts its bundled provider as your normal user. Start, Stop, tray
controls and **Start provider with app** work without administrator access.
Closing into the tray retains the desktop owner; **Quit hStudio** stops it.

**Provider before login** is optional and off by default. Stop inference before
changing it. Enabling it explicitly installs/enables the native OS integration
through system authorization. Subsequent ordinary controls use that same
background owner without another installation or authorization. The desktop
never starts a competing provider while this mode is active.

| Platform | Startup integration | Provider/tool identity | Control |
| --- | --- | --- | --- |
| Linux | systemd system unit | Installing user, with configured GPU groups | Scoped PolicyKit actions and private Unix socket |
| macOS | launchd system daemon | Installing user | Private activation/control sockets |
| Windows | SCM bootstrap and separate user process | Installing user, normal-user token | Scoped service DACL and authenticated local named pipe |

## Windows identity

The Windows SCM bootstrap is a small native executable that only starts and
supervises the user process. It runs as LocalSystem and is stored with immutable
configuration in an administrator-owned ProgramData directory. It does not load
the desktop framework, model engine, HTTP listeners or agent tools.

Windows S4U creates a token for the configured account without a personal
password. The bootstrap reduces it with the Windows NORMALUSER policy, sets
medium integrity and verifies the user SID, groups and privileges before
starting hStudio. The worker verifies its token again before initializing app
state. The same process and account execute tools before and after desktop
login; opening the app does not replace the tool identity.

The child has a private noninteractive window station and desktop. A job owns
its process tree. Service shutdown closes that tree and releases the profile
and desktop handles. No application-specific Windows account, broad user-folder
ACL grant or stored password is created. Uninstall never deletes the user's
profile, model files or chat data.

Passwordless logon does not supply EFS keys, DPAPI-bound user credentials or an
interactive session's mapped drives. Microsoft Entra-only accounts are currently
unsupported for this mode and receive an automatic startup limitation in
Settings. The native fixture covers a local SAM user connected to a Microsoft
account. Domain configurations require their own authentication/network setup;
that fixture does not establish domain behavior.

## Inference and chat ownership

Stop unloads inference while the background owner keeps chat and local controls
available in either mode. External-model conversations can continue, including
through Chat sharing. **Quit hStudio** shuts down the ordinary desktop owner.
In before-login mode, quitting the desktop leaves the registered owner running.
Disabling Chat sharing closes its listener. Disabling before-login mode, removing
the service or installing an app update shuts down the owner when necessary.

While before-login mode is enabled, the desktop startup options are on and
locked. hStudio retains the previous choices and restores them when the switch
is turned off. Ordinary settings saves do not change this mode or discard its
saved choices. Unrelated unsaved settings remain available to save or cancel.

Mode changes wait for local operations and refuse to silently interrupt active
external chat. An ambiguous setup operation blocks a competing Start until its
result is reconciled.

## Removal

Turning off **Provider before login** removes the selected provider integration.
Models, downloads, settings, credentials and source remain intact.
Cancelling OS authorization preserves the prior mode.

- Linux removes its managed systemd unit, enablement, scoped PolicyKit rule and
  action, boot helper and managed integration files. Unknown files are retained.
- macOS removes the LaunchDaemon, activation socket, protected service files,
  installation lock and verified staged runtime. Unknown contents and model
  weights are retained.
- Windows removes its SCM registration and fixed protected bootstrap files. It
  removes no personal files, user account, profile or model-folder permissions.
  Unknown files or unexpected native registrations are retained for review.

## Prerequisites and development

Executable, runtime and data paths must remain available. Linux boot startup
requires systemd and PolicyKit; ordinary inference does not. The systemd unit
tracks required model/project volumes and Settings offers a scoped setup update
if a separate volume is added. Temporary AppImage mounts cannot host a
persistent boot service.

macOS stages the verified executable and runtime outside Desktop/Documents
privacy restrictions. Packaged apps retain their signed bundle structure; source
builds use the standalone executable. Each staged generation must complete its
own launchd boot check before setup is considered ready. The LaunchDaemon and
log directory remain root-protected, while its two log files are private and
writable by the provider user. A failed launch is reported under the startup
switch with **Repair setup**; temporary disconnection and ordinary Stop do not
request repair. Model and project access still follows OS rules.
[Disk unlock and resource access](STARTUP_ACCESS.md) explains FileVault,
login-activated Linux homes and Windows credential-bound resources. The app does
not disable encryption automatically.

For source development, stop the provider and turn off **Provider before login**
if enabled, then close the desktop app before rebuilding. Inference Stop alone
retains the chat/control owner, which can keep the old executable in use. Reopen
the rebuilt app and enable startup again if needed. No terminal service commands
are required. Desktop login startup needs a stable native build rather than a
Vite-dependent development process.
