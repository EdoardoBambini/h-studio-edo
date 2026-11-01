# Startup and resource access

**Provider before login** starts the provider before a graphical desktop session.
It cannot bypass disk encryption, unavailable volumes or operating-system access
rules. The provider and its tools need access to the configured models, app data
and any project files they use.

## Where limitations appear

Settings shows detected startup limitations directly below **Provider before
login**. The card is absent when no relevant limitation is found. It contains a
system-settings action or an official guide where available. Checks do not
disable encryption, unlock disks or change permissions automatically.

A file missing in ordinary desktop mode is not a before-login limitation. An
unavailable model is reported for that profile and in the chat's rejected send;
other models remain selectable. If the chat store is unavailable, the remote
browser shows a dedicated page with the host, explanation and available guide.
It checks again and restores chat when access returns.

If the operating system cannot start the provider at all, it cannot serve a web
error page. Review the host's startup limitations before relying on access after
a restart.

## macOS

The LaunchDaemon runs as the installing user. FileVault requires the initial
startup unlock before the provider's files on that volume become available.
After that unlock, opening a graphical desktop is not required.

hStudio detects FileVault and offers **Open FileVault settings** plus Apple's
[FileVault guide](https://support.apple.com/guide/mac-help/mchlp2560/mac).
Turning FileVault off is a manual choice that reduces disk protection. hStudio
does not change that setting. Privacy-controlled folders and external disks
retain their own permissions; see Apple's
[file permissions guide](https://support.apple.com/guide/mac-help/mchlp1203/mac).

## Linux

A system disk unlocked during boot is different from a home folder activated
only when its user signs in. A LUKS volume unlocked at startup can serve models
without a graphical login. A home managed by PAM, eCryptfs, fscrypt or
systemd-homed can require its own login activation.

The checks look for the actual home/mount configuration. Merely having a PAM
module installed does not produce an encrypted-home warning. Encryption notices
are tied to volumes used by the provider rather than unrelated attached disks.

The systemd unit depends on configured app, model and project paths. If a newly
configured separate volume is not in its dependencies, Settings offers **Update startup setup** after inference is stopped. Mount and unlock configuration remain under the
distribution's control.

References: [Ubuntu storage encryption](https://documentation.ubuntu.com/security/security-features/storage/encryption-file/),
[systemd home activation](https://freedesktop.org/software/systemd/man/latest/pam_systemd_home.html),
[fscrypt](https://github.com/google/fscrypt#pam-module).

## Windows

A passwordless background logon does not inherit personal encryption keys or
Windows-authenticated network sessions. Ordinary filesystem permissions and
these credential-bound resources are separate concerns. A mapped drive letter
in a desktop session is not a reliable service path; configure a persistent
accessible location instead.

EFS resources are detected where Windows exposes their attributes, and actual
access failures receive a relevant explanation. Do not disable whole-disk
BitLocker to fix an ordinary permission error: TPM automatic unlock, a startup
PIN and a recovery prompt have different effects. hStudio does not assume that
BitLocker being enabled prevents startup.

References: [file encryption](https://learn.microsoft.com/windows/win32/fileio/file-encryption),
[services and mapped drives](https://learn.microsoft.com/windows/win32/services/services-and-redirected-drives),
[file access rights](https://learn.microsoft.com/windows/win32/fileio/file-security-and-access-rights).
