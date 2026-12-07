# rbw

This is an unofficial command line client for
[Bitwarden](https://bitwarden.com/). Although Bitwarden does come with its own
[command line client](https://help.bitwarden.com/article/cli/), it is
limited by being stateless - to use it, you're required to manually lock and
unlock the client, and pass the temporary keys around in environment variables,
which makes it very difficult to use. `rbw` avoids this problem by
maintaining a background process which is able to hold the keys in memory,
similar to the way that `ssh-agent` or `gpg-agent` work. This allows the client
to be used in a much simpler way, with the background agent taking care of
maintaining the necessary state.

An optional desktop client, `rbw-gui`, provides a graphical vault browser and
compact password search while sharing the CLI's configuration and background
agent. See [Desktop GUI](#desktop-gui) for features, a screenshot, and build
instructions.

## Maintenance

I consider `rbw` to be essentially feature-complete for me at this point. While
I still use it on a daily basis, and will continue to fix regressions as they
occur, I am unlikely to spend time implementing new features on my own. If you
would like to see new functionality in `rbw`, I am more than happy to review
and merge pull requests implementing those features.

## Installation

### Arch Linux

`rbw` is available in the [extra
repository](https://archlinux.org/packages/extra/x86_64/rbw/).
Alternatively, you can install
[`rbw-git`](https://aur.archlinux.org/packages/rbw-git/) from the AUR, which
will always build from the latest master commit.

### Debian/Ubuntu

You can download a Debian package from
[https://git.tozt.net/rbw/releases/deb/
](https://git.tozt.net/rbw/releases/deb/). The packages are signed by
[`minisign`](https://github.com/jedisct1/minisign), and can be verified using
the public key `RWTM0AZ5RpROOfAIWx1HvYQ6pw1+FKwN6526UFTKNImP/Hz3ynCFst3r`.

### Fedora/EPEL

`rbw` is available in [Fedora and EPEL 9](https://bodhi.fedoraproject.org/updates/?packages=rust-rbw)
(for RHEL and compatible distributions).

You can install it using `sudo dnf install rbw`.

### Homebrew

`rbw` is available in the [Homebrew repository](https://formulae.brew.sh/formula/rbw). You can install it via `brew install rbw`.

### Nix

`rbw` is available in the
[NixOS repository](https://search.nixos.org/packages?show=rbw). You can try
it out via `nix-shell -p rbw`.

### Alpine

`rbw` is available in the [testing repository](https://pkgs.alpinelinux.org/packages?name=rbw).
If you are not using the `edge` version of alpine you have to [enable the repository manually](https://wiki.alpinelinux.org/wiki/Repositories#Testing).

### Other

With a working Rust installation, `rbw` can be installed via `cargo install
--locked rbw`. This requires that the
[`pinentry`](https://www.gnupg.org/related_software/pinentry/index.en.html)
program is installed (to display password prompts).

## Desktop GUI

`rbw-gui` is an optional, read-only desktop client built with GPUI. It shares
the CLI's account configuration, encrypted local database, PIN support, and
agent, so both interfaces use the same vault and lock state.

* Search entries by name, username, or URL, filter by type or folder, and browse
  item details.
* Copy fields, reveal secrets, and generate TOTP codes locally. Copied content
  is cleared after 30 seconds if the clipboard still contains that value.
* Open a compact password search with `Ctrl+K`, the tray menu, or
  `rbw-gui --search`; select a result and press Enter to copy its password.
* Sync or lock the vault from the window or Linux system tray. On supported
  Linux desktops, locking the screen also locks the shared agent.
* Choose a system, light, or dark appearance, configure tray behavior, and
  enable or disable website icons in Settings.

![rbw-gui settings showing appearance, tray behavior, website icons, and security options](gui/gui.png)

Build the CLI, agent, and GUI from the repository root:

```sh
cargo build --locked --bins
cargo build --locked -p rbw-gui
./target/debug/rbw-gui
```

Configure your account with `rbw config`, then run `rbw login` and `rbw sync`
before opening the GUI. A graphical session and the GPUI build dependencies
are required; the desktop client has been smoke-tested on KDE Wayland.
Account setup and vault editing use the CLI. See the [GUI documentation](gui/README.md)
for dependencies, desktop launcher installation, shortcuts, and tray behavior.

## Configuration

Configuration options are set using the `rbw config` command. Available
configuration options:

* `email`: The email address to use as the account name when logging into the
  Bitwarden server. Required.
* `sso_id`: The SSO organization ID. Defaults to regular login process if unset.
* `base_url`: The URL of the Bitwarden server to use. Defaults to the official
  server at `https://api.bitwarden.com/` if unset.
* `identity_url`: The URL of the Bitwarden identity server to use. If unset,
  will use the `/identity` path on the configured `base_url`, or
  `https://identity.bitwarden.com/` if no `base_url` is set.
* `ui_url`: The URL of the Bitwarden UI to use. If unset,
  will default to `https://vault.bitwarden.com/`.
* `notifications_url`: The URL of the Bitwarden notifications server to use.
  If unset, will use the `/notifications` path on the configured `base_url`,
  or `https://notifications.bitwarden.com/` if no `base_url` is set.
* `lock_timeout`: The number of seconds to keep the master keys in memory for
  before requiring the password to be entered again. Defaults to `3600` (one
  hour).
* `sync_interval`: `rbw` will automatically sync the database from the server
  at an interval of this many seconds, while the agent is running. Setting
  this value to `0` disables this behavior. Defaults to `3600` (one hour).
* `pinentry`: The
  [pinentry](https://www.gnupg.org/related_software/pinentry/index.html)
  executable to use. Defaults to `pinentry`. Set it to `auto` with
  `rbw config set pinentry auto` to choose for each request: local graphical
  sessions prefer `pinentry-qt`, while SSH sessions with a terminal and
  sessions without a graphical display prefer `pinentry-curses`. The system
  `pinentry` is used if the preferred executable is missing. Graphical
  requests can also fall back to curses when a terminal is available.
  Cancellation does not trigger a fallback. Explicit executable names or
  paths continue to select that program directly. For piped input, set
  `RBW_TTY=$(tty)` before running the pipeline if terminal prompts are needed.

### Profiles

`rbw` supports different configuration profiles, which can be switched
between by using the `RBW_PROFILE` environment variable. Setting it to a name
(for example, `RBW_PROFILE=work` or `RBW_PROFILE=personal`) can be used to
switch between several different vaults - each will use its own separate
configuration, local vault, and agent.

## Quick Unlock (PIN)

`rbw` supports unlocking your vault with a short PIN instead of your master password. The PIN protects a device-bound local secret that is used to encrypt your vault keys. This provides quick access while maintaining security: an attacker who gains read access to your storage cannot decrypt your vault without both the PIN and the device-bound local secret.

### Supported Backends

Two backend options are available for storing the local secret:

#### `age` Backend

Uses [age](https://github.com/FiloSottile/age) encryption with plugin-based identities. Only age plugins are supported (not regular age identities) to ensure the local secret is bound to hardware.

**Supported age plugins:**
- [`age-plugin-yubikey`](https://github.com/str4d/age-plugin-yubikey) - Uses YubiKey PIV
- [`age-plugin-tpm`](https://github.com/Foxboron/age-plugin-tpm) - Uses TPM 2.0
- [`age-plugin-se`](https://github.com/remko/age-plugin-se) - Uses macOS/iOS Secure Enclave

**Setup:**

1. Install your chosen age plugin and generate an identity
2. Configure the path to the identity file in rbw:
   ```sh
   rbw config set age_identity_file_path /path/to/your/age/identity.txt
   ```
3. Register the PIN:
   ```sh
   rbw pin set --backend age
   ```

#### `os-keyring` Backend

Uses your operating system's native keyring (macOS Keychain, Windows Credential Manager, or Linux Secret Service).

On Linux, the KWallet compatibility folder is named `Bitwarden`. Existing Secret Service credentials are migrated to this display name when the PIN backend next reads or writes the local secret; the credential's internal `rbw` identity is retained so PIN unlock continues to find it.

**Setup:**
```sh
rbw pin set --backend os-keyring
```

#### `plain` Backend

Stores the PIN and the random local secret together in an authenticated encrypted envelope inside `rbw-pin-state.json`, without requiring Keyring or age:

```sh
rbw pin set --backend plain
```

The envelope uses Argon2id (8 MiB, two iterations, one lane), a random 16-byte salt, and XChaCha20-Poly1305 with a random 24-byte nonce. The version and current profile are bound as authenticated context. Linux machine-id is used, falling back to rbw's existing device ID on systems without machine-id. AEAD authentication must succeed before the recovered PIN enters the existing PIN verification flow. Empty PINs are rejected. The state file is atomically replaced with permissions `0600`; clearing PIN removes it. Changing the machine ID prevents recovery, so keep the master password available. This is convenience-grade protection: the machine identifier is not a secret, and a local attacker with the state file and machine ID can recover the PIN. Keyring and age retain their existing behavior and do not store a PIN copy.

### Usage

Once configured, `rbw unlock` will prompt for your PIN instead of your master password. If PIN unlock fails, it automatically falls back to the master password.

**Manage PIN:**
```sh
# Set up PIN with a backend
rbw pin set --backend age
rbw pin set --backend os-keyring

# Check PIN status
rbw pin status

# Remove PIN
rbw pin clear
```

### Empty PIN with Hardware Tokens

For hardware token workflows where the security comes entirely from the hardware (e.g., YubiKey requiring touch), you can use an empty PIN:

```sh
rbw pin set --backend age --empty-pin
```

This skips PIN entry but still requires the hardware token for unlock.

## Usage

Commands can generally be used directly, and will handle logging in or
unlocking as necessary. For instance, running `rbw ls` will run `rbw unlock` to
unlock the password database before generating the list of entries (but will
not attempt to log in to the server), `rbw sync` will automatically run `rbw
login` to log in to the server before downloading the password database (but
will not unlock the database), and `rbw add` will do both.

Logging into the server and unlocking the database will only be done as
necessary, so running `rbw login` when you are already logged in will do
nothing, and similarly for `rbw unlock`. If necessary, you can explicitly log
out by running `rbw purge`, and you can explicitly lock the database by running
`rbw lock` or `rbw stop-agent`.

`rbw help` can be used to get more information about the available
functionality.

Run `rbw get <name>` to get your passwords. If you also want to get the username
or the note associated, you can use the flag `--full`. You can also use the flag
`--field={field}` to get whatever default or custom field you want. The `--raw`
flag will show the output as JSON. In addition to matching against the name,
you can pass a UUID as the name to search for the entry with that id, or a
URL to search for an entry with a matching website entry.

*Note to users of the official Bitwarden server (at bitwarden.com)*: The
official server has a tendency to detect command line traffic as bot traffic
(see [this issue](https://github.com/bitwarden/cli/issues/383) for details). In
order to use `rbw` with the official Bitwarden server, you will need to first
run `rbw register` to register each device using `rbw` with the Bitwarden
server. This will prompt you for your personal API key which you can find using
the instructions [here](https://bitwarden.com/help/article/personal-api-key/).

### SSH Agent

`rbw-agent` includes a built-in SSH agent for signing SSH authentication
challenges directly. To use it, ensure that rbw is running (in order to make
it start handling ssh agent requests), and then point your SSH client to the
SSH agent socket:

```sh
rbw unlock
export SSH_AUTH_SOCK="$XDG_RUNTIME_DIR/rbw/ssh-agent-socket"
```

If you're using a profile, the socket will be located at
`"XDG_RUNTIME_DIR/rbw-<profile>/ssh-agent-socket"`.

## Related projects

* [rofi-rbw](https://github.com/fdw/rofi-rbw): A rofi frontend for Bitwarden
* [bw-ssh](https://framagit.org/Glandos/bw-ssh/): Manage SSH key passphrases in Bitwarden
* [rbw-menu](https://github.com/rbuchberger/rbw-menu): Tiny menu picker for rbw
* [ulauncher-rbw](https://0xacab.org/varac-projects/ulauncher-rbw): [Ulauncher](https://ulauncher.io/) rbw extension
