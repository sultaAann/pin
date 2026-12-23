<div align="center">

<img src="assets/logo.svg" width="112" height="112" alt="pin">

# pin

**A fast, private clipboard manager for the Mac.**

Everything you copy, one keystroke away — encrypted, searchable, yours.

[Download Pin.zip](https://github.com/sultaAann/pin/releases/latest/download/Pin.zip) ·
[Install](#install) ·
[Shortcuts](#shortcuts) ·
[Build from source](#build-from-source)

<img src="assets/demo.svg" width="780" alt="Pin's window: copied JSON is beautified in the preview, then the history is searched">

</div>

---

## What it does

- **Remembers what you copy.** Text, links, rich text, images and files land in a history
  you open with <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>C</kbd>.
- **Finds it again.** Type to search; filter by text, links, images, files or pinned items.
- **Keeps the important bits.** Pin an entry to keep it on top and give it its own hotkey,
  <kbd>⌘</kbd> <kbd>⌃</kbd> <kbd>1</kbd>–<kbd>9</kbd>, that copies it without opening the window.
- **Tidies JSON.** Beautify or minify copied JSON right in the preview and copy the result.
- **Runs small developer calls.** Make a UUID v5 in your own namespace, hash, sign, encrypt or
  decrypt with a key, without writing a program for it.
- **Locks away secrets.** Passwords and tokens go to a separate vault behind a master
  password. They never show up in history or search.
- **Stays private.** History is encrypted on disk with a key kept in the macOS keychain.
  Nothing leaves your Mac.
- **Stays out of the way.** No Dock icon, near-zero CPU when idle, starts at login if you
  want it to.

## Install

With [Homebrew](https://brew.sh):

```sh
brew install --cask sultaaann/tap/pin
```

Then continue from step 2. Or install it by hand:

1. Download **[Pin.zip](https://github.com/sultaAann/pin/releases/latest/download/Pin.zip)**,
   unzip it and move **Pin.app** to **Applications**. On the
   [release page](https://github.com/sultaAann/pin/releases/latest) it is under **Assets**;
   the **Source code** archives there are the project's code, not the app.
2. Open Pin. It isn't notarized by Apple yet, so macOS blocks it the first time. Click
   **Open Anyway** in **System Settings → Privacy & Security**, or run once:

   ```sh
   xattr -dr com.apple.quarantine /Applications/Pin.app
   ```

3. When macOS asks to let Pin use its key in the keychain, choose **Always Allow**.

Press <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>C</kbd> to open it. To start Pin with your Mac, turn on
**Launch at Login** in the **⋯** menu.

To update, run `brew upgrade --cask pin`, or replace Pin.app with the new version if you
installed it by hand.

## Shortcuts

| Keys | Action |
|---|---|
| <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>C</kbd> | Open or close Pin |
| <kbd>↑</kbd> <kbd>↓</kbd>, <kbd>↩</kbd> | Choose an entry, copy it |
| <kbd>⌘</kbd> <kbd>1</kbd>–<kbd>9</kbd> | Copy one of the first nine entries |
| <kbd>Tab</kbd> | Next filter |
| <kbd>⌘</kbd> <kbd>↩</kbd> | All actions for the entry |
| <kbd>⌘</kbd> <kbd>J</kbd> | Show JSON as copied, beautified or minified |
| <kbd>⌘</kbd> <kbd>P</kbd> | Pin or unpin |
| <kbd>⌘</kbd> <kbd>S</kbd> | Move to secrets |
| <kbd>⌘</kbd> <kbd>⌫</kbd> | Delete |
| <kbd>/</kbd> | Open secrets; <kbd>⌫</kbd> goes back |
| <kbd>></kbd> | Open tools; <kbd>⌫</kbd> goes back |
| <kbd>⌘</kbd> <kbd>⌃</kbd> <kbd>1</kbd>–<kbd>9</kbd> | Copy a pinned slot from anywhere |
| <kbd>Esc</kbd> | Clear the search, then close |

## Secrets

Open secrets with <kbd>/</kbd> or the **Secrets** button. The first time, pick a master
password; Pin then shows a **recovery key** once. Keep it somewhere safe: it is the only way
back in if you forget the password.

Move a copied password into the vault with <kbd>⌘</kbd> <kbd>S</kbd>. Copying a secret
hides it from other clipboard managers and clears the clipboard after 90 seconds. The vault
locks itself after 5 minutes without use.

## Tools

Open tools with <kbd>></kbd> or the **Tools** button. They repeat what a line of your code does,
such as `uuid.NewSHA1(namespace, data)` or a decrypt with a key: pick a tool, fill in its
arguments and the result is there as you type; <kbd>↩</kbd> copies it.

- The data starts as the last text you copied. <kbd>Tab</kbd> goes to the next empty field, and
  the **▾** button fills a field from history.
- Say how each value is written: text, hex, Base64 or UUID. **Template** builds the data from
  parts, like `{user}:{order}`.
- Not sure how something was encrypted? <kbd>⌘</kbd> <kbd>D</kbd> tries the usual settings with
  your key.
- <kbd>⌘</kbd> <kbd>S</kbd> saves the settings under a name. A key can come from Secrets; typed
  keys are never saved.
- Decrypted text stays out of history and leaves the clipboard after 90 seconds.

## Platforms

| | Status |
|---|---|
| macOS 12+ (Apple Silicon and Intel) | Works |
| Linux | In progress |
| Windows | Planned |

## Build from source

You need [Rust](https://rustup.rs); the version is pinned in `rust-toolchain.toml`.

```sh
cargo run -p pin-app       # run the app
cargo test --workspace     # run the tests
scripts/bundle-macos.sh    # build dist/Pin.app and dist/Pin.zip
```

On Linux, the UI also needs `libxkbcommon-dev libwayland-dev libx11-dev libgl1-mesa-dev`.

The code is split into `pin-core` (storage, search, secrets), `pin-clipboard` (system
clipboard), `pin-app` (the window) and `pin-cli`. Releases are described in
[docs/releasing.md](docs/releasing.md).

## License

[MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), at your option.
