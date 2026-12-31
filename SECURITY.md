# Security and data storage

Ruycast runs your configured commands with your user account. Its control interface is intended for you and your local tools.

## Stored on your Mac

The profile defaults to `~/.config/ruycast`, with owner-only directory permissions. Config, clipboard history, image assets and analytics use owner-only files. Clipboard contents are not encrypted by Ruycast; your Mac's storage protection applies.

Configuration can live in a separate folder selected through Settings or `ruycast config directory`. Only `config.json` is portable; history, logs, sockets and locks stay in the local profile. Configuration may contain private URLs, snippet text and script paths: keep your chosen folder outside the public source checkout. A synced folder uses your sync provider’s privacy and access controls. The previous config remains as a local recovery copy after relocation.

Text in copied images is read on this Mac by the Vision framework of macOS, in a separate short-lived process, and stored with the history; `clipboard.recognizeText` switches it off. A deleted item can be brought back for one minute; until then its text is in memory and its image in the private profile. Quitting removes both; after a crash the next start removes the image. A prefilled quicklink never keeps a user name or password from the address. Creating a quicklink reads the address and title of the browser tab in front, only with the Automation permission of macOS, and never of a Chromium window in private mode; Safari does not tell whether a window is private.

Clipboard history skips concealed, transient and generated pasteboard types, configured excluded apps, and app-switch intervals where attribution is uncertain. Passwords and supported 1Password bundle identifiers are excluded by default. History is bounded by item count, age and asset size. File copies retain references to the original files.

Analytics stores bounded local aggregates and recent fixed diagnostic categories. Command identifiers are hashed in its file. Queries, clipboard bodies, script arguments, stdout and stderr are excluded. Aggregate export removes command identifiers and event timelines. [Analytics details](docs/ANALYTICS.md).

Password-generator history uses macOS Keychain. A new password is copied first and saved there afterwards. Until macOS answers, the value is in the memory of Ruycast and on the clipboard, marked as concealed; it is written nowhere else. If you refuse, or Ruycast quits before the answer, only the clipboard still has it. `password-unsaved` in the profile is an empty file that exists from just before the copy until the value is saved or you were told that it was not. It holds no value, only the fact that one was waiting. Compatibility with the earlier Utilities history is optional at use time; no passwords or signing material are bundled.

A masked text in Text History is not shown in the launcher, notices, command-line answers, logs or analytics, and search does not match its content. Its length and its name are shown. The mask protects against people who see your screen, not against software or people with access to your account: `utilities.json` holds the text itself, readable by your account only.

The separate owner-only command log stores identifiers, execution metadata and redacted, bounded error text. It excludes successful output, inputs and clipboard data; provider error excerpts should be reviewed before sharing. It is not included in analytics export. [Command diagnostics](docs/DIAGNOSTICS.md).

Website icons make requests to website origins and discovered icon URLs. Quicklink credentials, paths, query strings and fragments are removed from the initial origin request. Fetches use a bounded downloader and local cache. A website cannot redirect them to this Mac or to addresses in a local network, unless the quicklink itself goes there, nor from HTTPS to HTTP. A public name that resolves to a local address is not recognized.

## Private writes and recovery

Native JSON storage, CLI configuration writes, analytics export files and the website icon cache use descriptor-based private writers. It first secures an empty staging directory (0700, no extended ACL), then creates the payload file with mode 0600 under that ACL-free directory. Content is written only after owner, mode and ACL checks; replacing the destination is atomic. Merely changing a file's permissions after creation would allow inherited ACL access or an earlier reader to retain a descriptor.

Existing selected portable-folder permissions and ACLs are preserved. The local profile is explicitly owner-only (0700, no extended ACL) before native state reads or control-server startup and before CLI configuration writes; supported profile aliases are retained. Configuration initialization and relocation publish with an atomic no-replace rename, so an existing file or symlink is preserved. The internal clipboard asset directory is kept owner-only with no inherited ACL before new image files are created. These measures do not encrypt content or revoke descriptors opened before the protection was installed. Sync services, deliberate later sharing and administrator access retain their own policies.

The destination filesystem must support these private permissions and ACL checks. Normal masks 000, 022 and 077 work; an unsearchable creation mask such as 0777 fails before payload creation and preserves the old destination. Normal failed writes remove their own temporary stage. A forced termination can leave a private `.ruycast-*.tmp` directory; unknown older temporary files are not automatically deleted. CLI configuration writes retain file and parent-directory synchronization; native create-only configuration publication also synchronizes. A synchronization error after publication can report failure after the destination has changed, so inspect the actual state before retrying. Atomic replacement is not a general claim of power-loss durability or protection against hostile processes running as the same user.

## Command and operating-system boundaries

The private Unix socket is restricted to the profile owner. It is not a network API or an authentication boundary against other processes running as your user. Such a process can start your commands through it and so use the permissions you gave Ruycast, such as Accessibility. A password from Password History is the exception: outside the launcher Ruycast always asks on screen before it copies one, whatever the caller says.

Scripts receive arguments without shell interpolation, and passwords on standard input instead; a value that was typed, copied or selected is never read as a placeholder. They have deadlines and bounded captured output, and run in an owned process group. Only configure executables you trust. Scripts from the script folder run after you approved their exact contents; links and assistants reach only what you allow. [Threat model](docs/OUTSIDE.md#threat-model). Process actions recheck the selected PID, owner and start time before acting.

Accessibility enables window control and text/key delivery. With **Join Copies** on (off by default), macOS also tells Ruycast about key presses in other apps, except in password fields; Ruycast looks only for ⌘C and keeps no keys. Ruycast does not edit macOS's permission database or grant itself access. Updates preserve the signing identity; changing your identity or moving to another distribution identity can require new permission approval.

## Reporting a problem

For a vulnerability, use the repository's private security reporting when available. If a private channel is not available, open an issue asking for a private contact without including credentials, clipboard contents or exploit details. For ordinary bugs, share the smallest reproducible example and an aggregate diagnostic export.
