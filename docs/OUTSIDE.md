# Scripts, links and assistants

Three ways to start something in Ruycast that do not begin with your keyboard: files in a folder, `ruycast://` links and assistants that speak the Model Context Protocol. All three stay on this Mac and all three refuse by default.

## Threat model

- **Worth protecting:** your account (a script can do anything you can), clipboard history, snippet texts, configuration and running apps.
- **A link can come from anyone**, such as a web page, mail or document. Its text is not trusted. It is parsed strictly, limited in size and rate, and starts nothing without a question on screen, unless you allowed links for that command. It never changes the configuration, reads the clipboard, force quits or approves a script.
- **A link also takes the keyboard.** The next Return may be meant for the app you were in. A launcher that a link opened says so, chooses no row and ignores Return until you typed or chose something yourself, at least a second after the last key. Its text never becomes the input of a command. The button in a question waits for a second and for released keys.
- **An assistant can be misled** by what it reads. It sees only the commands you allowed. The app checks this for every call, not the `ruycast mcp` process. Results are the command's own text, at most 64 KiB.
- **A file can land in the script folder** through a sync service, an archive or a mistake. It runs only after you approved those exact bytes on this Mac, and the hash is checked again right before it starts. This also holds for commands of your own that run a file from the folder.
- **A synced `config.json` can change.** Permissions for links and assistants are therefore not in it. They are kept for the command as it was when you allowed it: its kind, target, arguments, title, `confirm` and approved files. A changed command has to be allowed again.
- **A synced profile** carries no permission either. Approvals and permissions are in `~/Library/Application Support/Ruycast`, in one file per profile. The file names the Mac it was made on, so a plain copy does not count on another one. That is no protection against someone who can edit the file.

Not covered:

- Another process that already runs as you. It can write your files and use the private socket, so it does not need any of this.
- **The contents of scripts outside the folder.** A command of your own that runs `~/bin/tool.sh` runs whatever is in that file. Permission for a link or an assistant is bound to the command, not to those contents.
- Files that a script loads itself, such as a sourced file, a data file, a Ruby `require` or a package in `node_modules`. The exceptions are Python and Node: code files next to the script and in folders below it (`.py`, `.so`, `.pyc`, `.js`, `.mjs`, `.cjs`, `.ts`, `.mts`, `.node`) are part of what you approve.
- A file swapped in the instant between the last check and the start.

## Script folder

Executable files in `scripts`, next to `config.json`, appear as commands. Choose another folder in **Settings → Advanced → Script Folder**, or with `ruycast config set scriptFolder '"~/Scripts"'`. Changes are picked up by themselves.

```sh
#!/bin/sh
# ruycast: title = Say hello
# ruycast: subtitle = Greets someone
# ruycast: icon = hand.wave
# ruycast: aliases = hello, greet
# ruycast: argument = Name
# ruycast: argument = Tone; type=choice; options=warm, short; default=warm
# ruycast: output = notice
printf 'Hello, %s\n' "$1"
```

The settings are comments at the top of the file, one per line, in the comment style of any language (`#`, `//`, `--`, `;`, `%`). The script stays one file that also runs outside Ruycast. Reading stops at the first line that is not a comment.

| Setting | Meaning |
|---|---|
| `title`, `subtitle` | Texts in the launcher; the title is the file name when omitted |
| `icon` | Name of an SF Symbol |
| `aliases` | Other names, separated by commas |
| `keyword` | One word to type before the text of a single argument |
| `argument` | `Name`, then optionally `type=text`, `type=choice` or `type=password`, `options=a, b`, `default=a`, `optional`, `remember`, `dash`, separated by `;`. [What they mean](CONFIG.md#arguments). Up to ten; the script gets them in this order, and an empty text for one left out. Passwords come [another way](#passwords) |
| `output` | `none` ignores the output, `notice` shows its first line, `detail` shows all of it, `choices` expects [a list to choose from](CONFIG.md#interactive-script-choices) and runs the script again with the chosen value as its only argument |
| `confirm` | `true` asks before every run |
| `timeout` | 0.1–300 seconds; 30 when omitted |

### Passwords

Other processes can read the arguments and the environment of a script, so it gets a password argument on standard input instead: one line for each, in the order of the header, also for an optional one that was left empty. They are not among `$1`, `$2` and so on.

```sh
#!/bin/sh
# ruycast: title = Sign in
# ruycast: argument = Name
# ruycast: argument = Password; type=password
IFS= read -r password
printf '%s' "$password" | example-login --user "$1" --password-stdin
```

Do not pass it on as an argument of another program, for the same reason. On the command line `ruycast run ID --input '{"Name":"Ada"}' --secrets` asks for the passwords without showing them, or reads one line for each from a pipe.

A script in `config.json` with a `type="password"` argument [gets it the same way](CONFIG.md#arguments).

A link cannot fill in a password: it opens the command in the launcher with its other values, and you type the password there. Running it then asks as for any other link. An assistant does not see a password argument, and a command that needs one is not offered to it.

Text from a link or an assistant may not start with `-`, because a program could read it as an option. If your script handles that, for example with `grep -- "$1"`, add `dash` to the argument. Write `--` before `"$1"` in any case: what you type yourself is not refused, and neither is copied or selected text.

Without `output`, a script behaves like any other script command. A program without comments uses a file next to it, `<file>.ruycast.json`, with the same names; its `arguments` is a list such as `[{"name":"Name","type":"choice","options":["a"],"optional":true}]`.

The folder and its files must be yours and not writable by others, files must be executable and at most 64 MiB, and symbolic and hard links are refused. Up to 100 scripts are used, found among the first 2,000 files. Files that are not executable and have no header are ignored. Scripts in subfolders are not listed. `ruycast scripts check` names every problem.

The first run of a new or changed script shows the file and its fingerprint and asks. Approvals stay on this Mac, so another Mac that syncs the folder asks again. If the file with approvals cannot be used, it is set aside and you are told.

- `ruycast scripts list`, `ruycast scripts check [SCRIPT]`
- `ruycast scripts new NAME [--interpreter NAME]` writes a file with the settings filled in and room for your own code
- `ruycast scripts approve SCRIPT [--digest DIGEST]`

The ID of a script is `scripts/FILE`. Set its hotkey and aliases in the launcher, or add an entry with that ID to `config.json`; only its `hotkey`, `aliases`, `enabled` and `confirm` count, the rest comes from the file. A script that a command of your own already points at is not listed twice and runs as you configured it, after the same approval. Moving the configuration folder does not move the scripts.

### Python and Node

A Python or Node script can load every code file in the folder, also by accident: a file named `json.py` replaces Python's own. Ruycast therefore approves a script together with those files, at most 500 of them and 64 MiB. After a change in one of them, each script in that language asks again. Ruycast does not use Python's compiled files in `__pycache__`. `node_modules` is not checked, and the question says so.

### Commands of your own that use the folder

A command in `config.json` asks for approval when it runs a file from the folder: as its target, as the script of an interpreter (`python3 /…/scripts/x.py`, also after `env X=1`), as an argument that is executable or starts with `#!`, or by its full path inside a longer text, such as `sh -c "~/…/scripts/x.sh | sort"` or `--run=/…/scripts/x.sh`. A file that is only read or written, such as a log, does not count. Links, shared files and files that a group can write are fine here, because the contents count. A file over 256 MiB cannot be checked, so it does not run.

A path that is put together while the command runs is not recognized, for example `cd ~/…/scripts && ./x.sh`, a variable other than `$HOME`, or a path with escaped spaces.

## Links

| Link | Does |
|---|---|
| `ruycast://open?scope=SCOPE&query=TEXT` | Opens `commands`, `snippets`, `quicklinks`, `files`, `windows` or `menus` |
| `ruycast://search?query=TEXT` | Opens the launcher with this text; nothing runs |
| `ruycast://run/COMMAND-ID?Name=TEXT` | Asks, then runs the command with these arguments |

Write other characters as `%20`-style codes. The text of a command with one input field is called `input`. **Copy Ruycast Link** (⌥⌘L) in the ⌘K menu gives the link of a command.

The question shows the title, every argument in full and that the request came from outside. Return alone does not agree: use ⌘Return or the button. `ruycast links allow ID` skips the question for one command as it is now; `ruycast links deny ID` brings it back. A command with `confirm` still asks. A choice list, a report or a form that a link leads to waits for you like the launcher itself: nothing in it is chosen, and Return, ⌘Return and ⌘K do nothing until you moved, typed or clicked. In a form Paste counts too, and the other shortcuts for text only work. This also holds for the list that follows a choice, for a view that an assistant opens and for a page in Settings. The wait is over when you close what came from outside or start something yourself, for example with a shortcut. `allow` fails for a command that never runs from a link, such as a snippet, and says why.

The question disappears after two minutes, and after that or after Cancel links are ignored for half a minute. A link is also ignored while you are editing something in the launcher.

Refused: links over 2048 characters, values over 1000, more than ten values, double or unknown values, invisible characters and unusual spaces, text that would make an argument of a script start with `-`, also after its modifiers, more than about 2,000 characters in one question, a link inside a link, more than five links in ten seconds, snippets, quicklinks that read the clipboard or the selection, scripts whose arguments read the clipboard, the selection or a snippet, built-in commands other than plain views and Lock Screen, and scripts you have not approved.

## Assistants (MCP)

```sh
ruycast mcp allow scripts/hello.sh       # nothing is offered until you do this
claude mcp add ruycast -- ruycast mcp    # Claude Code; other clients: command "ruycast", argument "mcp"
```

`ruycast mcp` is a Model Context Protocol server over standard input and output. It supports revision 2026-07-28 and, for clients that open with a handshake, 2025-11-25 and 2025-06-18. Ruycast must be running.

- `ruycast mcp allow ID` allows one command as it is now, `ruycast mcp deny ID` withdraws that. A command that is refused below cannot be allowed. `ruycast commands --all` shows the IDs.
- Names, descriptions and arguments of tools come from the command. A command with `confirm`, and every built-in, asks on screen first; the call waits for the answer.
- An allowed snippet returns its text instead of typing it. Snippets, quicklinks and scripts that read the clipboard or the selection are refused, and so is a script with a snippet in its arguments.
- A script whose code would come from outside is refused for assistants and links, such as `sh -c "say {argument name=\"Text\"}"`. Let the code read the value instead: `["-c", "say \"$1\"", "sh", "{argument name=\"Text\"}"]`. An argument with `options` may stand anywhere, because only your own options are accepted. Ruycast knows this of the usual shells, languages, `awk`, `sed`, `ssh`, `sqlite3` and programs that start another one, such as `env`; an option that it does not know counts as unsafe there. It cannot know what another program or your own script does with a value.
- A tool is named after the ID of its command. A changed script is not offered until you approve it.
- `ruycast mcp allow read-tools` adds two fixed tools: search command names (ID, title and kind, never targets or texts) and the app's version and health.
- Ending the client or cancelling a call stops the script it started. Calls appear in `ruycast logs` as `cli`.
