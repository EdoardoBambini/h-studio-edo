export type CertificateClientOs = "mac" | "windows" | "linux";
export interface CertificateSetup {
  command: string;
  fingerprint: string;
  fileName: string;
}

/** Only a single public PEM certificate is accepted: no shell text or private keys. */
export async function clientCertificateSetup(
  input: string,
  os: CertificateClientOs,
): Promise<CertificateSetup> {
  const pem = input.replace(/\r\n/g, "\n").trim();
  const match = pem.match(
    /^-----BEGIN CERTIFICATE-----\n([A-Za-z0-9+/=\n]+)\n-----END CERTIFICATE-----$/,
  );
  if (!match || pem.length > 32768)
    throw new Error("A single public CA certificate is required.");
  let der: Uint8Array;
  try {
    der = Uint8Array.from(atob(match[1].replace(/\n/g, "")), (c) =>
      c.charCodeAt(0),
    );
  } catch {
    throw new Error("The public CA certificate is invalid.");
  }
  if (!der.length) throw new Error("The public CA certificate is empty.");
  const digest = new Uint8Array(
    await crypto.subtle.digest("SHA-256", new Uint8Array(der).buffer),
  );
  const hex = [...digest]
    .map((value) => value.toString(16).padStart(2, "0"))
    .join("");
  const fingerprint = hex.toUpperCase().match(/../g)!.join(":");
  const fileName = `llama-deck-${hex.slice(0, 16)}.crt`;
  const lines = match[1].replace(/\n/g, "").match(/.{1,64}/g)!;
  const normalized = `-----BEGIN CERTIFICATE-----\n${lines.join("\n")}\n-----END CERTIFICATE-----`;
  const signatureLine = lines[Math.floor(lines.length / 2)];
  if (os === "windows")
    return {
      fingerprint,
      fileName,
      command: `& {
  $ErrorActionPreference = 'Stop'
  $directory = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Llama Deck\\certificates'
  New-Item -ItemType Directory -Force -Path $directory | Out-Null
  $certificate = Join-Path $directory '${fileName}'
  $bundle = Join-Path $directory 'extra-ca-bundle.pem'
  $utf8 = New-Object System.Text.UTF8Encoding($false)
  $publicCa = @'
${normalized}
'@
  [IO.File]::WriteAllText($certificate, $publicCa + [Environment]::NewLine, $utf8)

  # Preserve previously configured Node CAs in the shared bundle.
  if (!(Test-Path -LiteralPath $bundle)) { [IO.File]::WriteAllText($bundle, '', $utf8) }
  $previous = $env:NODE_EXTRA_CA_CERTS
  if (!$previous) { $previous = [Environment]::GetEnvironmentVariable('NODE_EXTRA_CA_CERTS', 'User') }
  if ($previous -and $previous -ne $bundle) {
    if (!(Test-Path -LiteralPath $previous -PathType Leaf)) { throw "Existing NODE_EXTRA_CA_CERTS file not found: $previous" }
    $marker = Join-Path $directory ('.imported-' + (Get-FileHash -LiteralPath $previous -Algorithm SHA256).Hash)
    if (!(Test-Path -LiteralPath $marker) -or !(Get-Item -LiteralPath $bundle).Length) {
      [IO.File]::AppendAllText($bundle, [IO.File]::ReadAllText($previous) + [Environment]::NewLine, $utf8)
      [IO.File]::WriteAllText($marker, '', $utf8)
    }
  }
  $publicCa = [IO.File]::ReadAllText($certificate)
  if (![IO.File]::ReadAllText($bundle).Contains($publicCa.Trim())) {
    [IO.File]::AppendAllText($bundle, $publicCa + [Environment]::NewLine, $utf8)
  }

  # Import for the current Windows user; approve the certificate prompt.
  Import-Certificate -FilePath $certificate -CertStoreLocation 'Cert:\\CurrentUser\\Root' | Out-Null
  $env:NODE_EXTRA_CA_CERTS = $bundle
  [Environment]::SetEnvironmentVariable('NODE_EXTRA_CA_CERTS', $bundle, 'User')
  Write-Host 'Certificate installed. Restart your harness, or start it from this PowerShell window.'
}`,
    };
  const directory =
    os === "mac"
      ? "$HOME/Library/Application Support/Llama Deck/certificates"
      : "\${XDG_CONFIG_HOME:-$HOME/.config}/llama-deck/certificates";
  const systemTrust =
    os === "mac"
      ? `# Trust this CA for SSL in the current user's login keychain.
/usr/bin/security add-trusted-cert -r trustRoot -p ssl -k "$HOME/Library/Keychains/login.keychain-db" "$certificate"`
      : `# Install into the distribution's system CA store.
if command -v update-ca-trust >/dev/null 2>&1; then
  sudo install -d -m 755 /etc/pki/ca-trust/source/anchors
  sudo install -m 644 "$certificate" "/etc/pki/ca-trust/source/anchors/${fileName}"
  sudo update-ca-trust extract
elif command -v update-ca-certificates >/dev/null 2>&1; then
  if [ -d /etc/pki/trust/anchors ]; then
    anchors=/etc/pki/trust/anchors
  else
    anchors=/usr/local/share/ca-certificates
  fi
  sudo install -d -m 755 "$anchors"
  sudo install -m 644 "$certificate" "$anchors/${fileName}"
  sudo update-ca-certificates
else
  printf '%s\\n' 'No supported system CA updater found. Node setup will still be configured below; use your distribution or client certificate settings for other apps.'
fi`;
  return {
    fingerprint,
    fileName,
    command: `if bash <<'LLAMA_DECK_CERTIFICATE_SETUP'
set -euo pipefail
umask 077
directory="${directory}"
mkdir -p "$directory"
certificate="$directory/${fileName}"
bundle="$directory/extra-ca-bundle.pem"
cat > "$certificate" <<'LLAMA_DECK_PUBLIC_CA'
${normalized}
LLAMA_DECK_PUBLIC_CA

# Preserve existing Node CAs and avoid appending the same file twice.
touch "$bundle"
if [ -n "\${NODE_EXTRA_CA_CERTS:-}" ] && [ "$NODE_EXTRA_CA_CERTS" != "$bundle" ]; then
  if [ ! -f "$NODE_EXTRA_CA_CERTS" ]; then
    printf '%s\\n' "Existing NODE_EXTRA_CA_CERTS file not found: $NODE_EXTRA_CA_CERTS" >&2
    exit 1
  fi
  checksum=$(cksum < "$NODE_EXTRA_CA_CERTS" | awk '{print $1 "-" $2}')
  marker="$directory/.imported-$checksum"
  if [ ! -e "$marker" ] || [ ! -s "$bundle" ]; then
    cat "$NODE_EXTRA_CA_CERTS" >> "$bundle"
    printf '\\n' >> "$bundle"
    touch "$marker"
  fi
fi
if ! grep -Fq -- '${signatureLine}' "$bundle"; then
  cat "$certificate" >> "$bundle"
  printf '\\n' >> "$bundle"
fi

${systemTrust}

# Configure future bash/zsh terminals without replacing their existing profiles.
env_file="$directory/node-extra-ca.sh"
printf 'export NODE_EXTRA_CA_CERTS=%q\\n' "$bundle" > "$env_file"
profile=''
client_shell="\${SHELL:-}"
case "\${client_shell##*/}" in
  zsh) profile="\${ZDOTDIR:-$HOME}/.zshrc" ;;
  bash) profile="$HOME/.bashrc" ;;
  *) printf '%s\\n' "For future terminals, source this file in your shell profile: $env_file" ;;
esac
if [ -n "$profile" ]; then
  printf -v source_line '. %q' "$env_file"
  if [ ! -f "$profile" ] || ! grep -Fqx -- "$source_line" "$profile"; then
    if [ -f "$profile" ]; then cp -p "$profile" "$profile.llama-deck-$(date +%Y%m%d%H%M%S).bak"; fi
    printf '\\n%s\\n' "$source_line" >> "$profile"
  fi
fi
LLAMA_DECK_CERTIFICATE_SETUP
then
  export NODE_EXTRA_CA_CERTS="${directory}/extra-ca-bundle.pem"
  printf '%s\\n' 'Certificate setup complete. Restart your harness, or start it from this terminal.'
fi`,
  };
}
