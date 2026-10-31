import { describe, it, expect } from "vitest";
import { execFileSync } from "node:child_process";
import {
  mkdtempSync,
  writeFileSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  rmSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { clientCertificateSetup } from "../../src/lib/clientCertificates";
const pem = (text: string) =>
  `-----BEGIN CERTIFICATE-----\n${Buffer.from(text.repeat(20))
    .toString("base64")
    .match(/.{1,64}/g)!
    .join("\n")}\n-----END CERTIFICATE-----`;
describe("client certificate setup commands", () => {
  it("embeds only a bounded public PEM certificate and rejects executable/private content", async () => {
    for (const value of [
      "",
      pem("ca") + "\n$(touch /tmp/unwanted)",
      "-----BEGIN PRIVATE KEY-----\nYQ==\n-----END PRIVATE KEY-----",
      pem("ca").replace("Y2Fj", "$(id)"),
    ]) {
      if (value === pem("ca")) continue;
      await expect(clientCertificateSetup(value, "linux")).rejects.toThrow();
    }
    const a = await clientCertificateSetup(pem("ca"), "mac");
    const b = await clientCertificateSetup(
      pem("ca").replace(/\n/g, "\r\n"),
      "windows",
    );
    expect(a.fileName).toBe(b.fileName);
    expect(a.fingerprint).toBe(b.fingerprint);
    expect(a.command).toContain(
      "/usr/bin/security add-trusted-cert -r trustRoot -p ssl",
    );
    expect(a.command).not.toContain("sudo security");
  });
  it("uses the Windows user certificate store and retains previous Node CA configuration", async () => {
    const setup = await clientCertificateSetup(pem("ca"), "windows");
    expect(setup.command).toContain("Cert:\\CurrentUser\\Root");
    expect(setup.command).not.toContain("LocalMachine");
    expect(setup.command).toContain("Get-FileHash");
    expect(setup.command).toContain(
      "SetEnvironmentVariable('NODE_EXTRA_CA_CERTS', $bundle, 'User')",
    );
    expect(setup.command).toContain("$env:NODE_EXTRA_CA_CERTS = $bundle");
  });
  it.skipIf(process.platform === "win32")("parses both POSIX command variants without importing certificates", async () => {
    for (const os of ["mac", "linux"] as const) {
      const setup = await clientCertificateSetup(pem("ca"), os);
      execFileSync("bash", ["-n"], { input: setup.command });
    }
  });
  it.skipIf(process.platform === "win32")("preserves other CAs and shell settings, handles spaces and is safe to rerun", async () => {
    const directory = mkdtempSync(
      path.join(tmpdir(), "llama deck certificate test "),
    );
    try {
      const bin = path.join(directory, "bin");
      mkdirSync(bin);
      writeFileSync(
        path.join(bin, "sudo"),
        '#!/bin/sh\nprintf "%s\\n" "$*" >> "$LLAMA_DECK_TEST_LOG"\n',
        { mode: 0o755 },
      );
      writeFileSync(
        path.join(bin, "update-ca-certificates"),
        "#!/bin/sh\nexit 0\n",
        { mode: 0o755 },
      );
      const previous = path.join(directory, "previous ca.pem");
      writeFileSync(previous, pem("existing trust"));
      const profile = path.join(directory, ".bashrc");
      writeFileSync(
        profile,
        "# Existing user settings\nexport EXISTING_SETTING=preserved\n",
      );
      const setup = await clientCertificateSetup(pem("new public ca"), "linux");
      const config = path.join(directory, "config with spaces");
      const environment = {
        ...process.env,
        HOME: directory,
        XDG_CONFIG_HOME: config,
        SHELL: "/bin/bash",
        PATH: bin + path.delimiter + process.env.PATH,
        NODE_EXTRA_CA_CERTS: previous,
        LLAMA_DECK_TEST_LOG: path.join(directory, "sudo.log"),
      };
      const run = () =>
        execFileSync(
          "bash",
          [
            "-c",
            setup.command + '\nprintf "BUNDLE=%s\\n" "$NODE_EXTRA_CA_CERTS"',
          ],
          { env: environment, encoding: "utf8" },
        );
      const bundle = path.join(
        config,
        "llama-deck/certificates/extra-ca-bundle.pem",
      );
      expect(run()).toContain(`BUNDLE=${bundle}`);
      const once = readFileSync(bundle, "utf8");
      expect(once).toContain(pem("existing trust"));
      expect(once).toContain(pem("new public ca"));
      run();
      expect(readFileSync(bundle, "utf8")).toBe(once);
      const settings = readFileSync(profile, "utf8");
      expect(settings).toContain("EXISTING_SETTING=preserved");
      expect(settings.match(/node-extra-ca/g)).toHaveLength(1);
      expect(
        readdirSync(directory).some(
          (name) =>
            name.startsWith(".bashrc.llama-deck-") && name.endsWith(".bak"),
        ),
      ).toBe(true);
      expect(readFileSync(path.join(directory, "sudo.log"), "utf8")).toContain(
        setup.fileName,
      );
    } finally {
      rmSync(directory, { recursive: true, force: true });
    }
  });
});
