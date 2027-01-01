# Pairbase

The database app for you and your AI. Open source, and in early development.

[Website](https://pairbase.onekazi.com) · [Docs](https://pairbase.onekazi.com/docs/) · [Download](https://github.com/iamkazihasanali/pairbase/releases/latest)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/browse-dark.webp">
  <img alt="The orders table in Pairbase with two changed values marked in yellow and a bar that says nothing is saved yet" src="docs/screenshots/browse-light.webp">
</picture>

## Install

On a Mac (macOS 14.5 or newer, Apple silicon or Intel), [download Pairbase.dmg](https://github.com/iamkazihasanali/pairbase/releases/latest/download/Pairbase.dmg), open it and drag Pairbase to Applications. Or paste this in Terminal:

```bash
curl -fsSL https://raw.githubusercontent.com/iamkazihasanali/pairbase/main/scripts/install.sh | sh
```

For Windows and Ubuntu, take the installer from the [latest release](https://github.com/iamkazihasanali/pairbase/releases/latest). Pairbase tells you when there is a new version.

## A look inside

**Review and undo row edits.** First you see each row before and after. Later you can take it back.

<table>
<tr>
<td width="50%">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/review-close-dark.webp">
  <img alt="The review screen, listing each changed row with its value now and after" src="docs/screenshots/review-close-light.webp">
</picture>

</td>
<td width="50%">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/undo-close-dark.webp">
  <img alt="The undo screen for a change to three rows, with the values before and after" src="docs/screenshots/undo-close-light.webp">
</picture>

</td>
</tr>
</table>

**Your AI asks. You answer.** Each suggestion opens with the tool's reason and the exact rows.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/ai-approve-close-dark.webp">
  <img alt="Pairbase asking whether Claude Code may change three rows in orders, with its reason and the values before and after" src="docs/screenshots/ai-approve-close-light.webp">
</picture>

**Paste a URL and plug in.** Behind SSH, a drawing shows how far the connection got.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/connect-ssh-dark.webp">
  <img alt="A new connection through an SSH server, with a drawing of the cable from this computer to the database" src="docs/screenshots/connect-ssh-light.webp">
</picture>

**See how the tables hang together.** Pairbase draws the whole database from its foreign keys.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/diagram-dark.webp">
  <img alt="A diagram of seven tables in a sample shop database and the links between them" src="docs/screenshots/diagram-light.webp">
</picture>

**Edit the diagram, or let your AI draw it.** A draft shows what is new and what changes. Nothing reaches the database until you apply it.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/diagram-edit-dark.webp">
  <img alt="A draft on the diagram, suggested by Claude Code: a new suppliers table linked from products, with nothing applied yet" src="docs/screenshots/diagram-edit-light.webp">
</picture>

All the data in these pictures is invented.

## What is in here

- `crates/pairbase-app/`: the desktop app. It connects to real PostgreSQL, MySQL, MariaDB, SQLite and MongoDB databases.
- `mockup/`: a clickable design with made-up data.
- `crates/pairbase-core/`: the working core. It connects, browses, previews a change, applies exactly the rows you approved, and undoes it.

## The desktop app

To build it yourself, `scripts/app.sh` makes `target/Pairbase.app` with Tauri 2 and opens it (macOS only, needs Rust). It works with PostgreSQL, MySQL, MariaDB, SQLite and MongoDB.

`scripts/dev.sh` runs it for working on it: saving a file in `crates/pairbase-app/ui` shows up in the open window. Styles change in place; anything else loads the page again, which drops edits you haven't saved. Changes to the Rust code need a restart. It needs Python 3 and opens your real connections, unless you set `PAIRBASE_DIR` to another folder.

- **Dashboard.** Opens first. Try a sample database creates a new local SQLite file with customers and orders. Pin a connection, label its environment, and see how many rows have unsaved edits. It shows your databases and changes from AI tools that wait for your approval.

- **Connections.** Paste the database URL. Pairbase reads the type, server and SSL from it, and asks only for what it doesn't say. "Enter details manually" opens the full form instead, for SSH, certificates or a SQLite file. "Show all databases" lists every database on the server under one connection, so the URL doesn't have to name one. They start closed, and each is read only when you open it. AI tools only reach the ones you share with them. Saved ones show as tiles on the dashboard. "Test connection" tries everything without saving; SSH and SSL also have their own test. "Save" keeps new settings without connecting, for when the database can't be reached. A saved password is only sent to the server and user it was saved for.
- **Browse.** Search all columns, filter with one or more conditions, sort by one or more columns, hide columns, and follow a link to the row it points to. The first 200 rows load at once, and more when you scroll to the end, up to 10,000. You can choose how many to load at a time.
- **Properties.** The Data tab shows rows. Properties shows table size, columns, indexes, links and the table definition. MongoDB shows fields from recent documents. There you can rename the table, add, change and delete columns, add and delete indexes, and add and delete links to other tables. "New table" in the list or in the diagram's right-click menu makes one, with its columns, primary key and links. You see the exact SQL before anything runs, and only that SQL runs. These changes can't be undone in Pairbase. SQLite can't change the type, default or required setting of a column that is already there, can only link a new one, and can't delete a link. AI tools can only design tables if you allow it, see below.
- **Diagram** (all but MongoDB). The button on the right edge draws the table on screen and the ones it links with. "Diagram" in the list draws the whole database. Drag to move, pinch or Ctrl-scroll to zoom, point at a table to bring out its links, and click it to open it. Right-click a table, a link or the empty space for everything you can do there. "Export" saves the whole diagram with every column as a PNG or SVG, or copies it as Mermaid text, which GitHub and Notion can draw.
- **Editing the diagram.** "Edit" turns the diagram into a draft. Choosing an edit for a table or link from the right-click menu does the same. Click a table to rename it or edit its columns, right-click to add a table or a column, and drag a column onto another table to link them. Click a line to change or remove a link. Nothing reaches your database until you apply it. A design that only makes new tables is applied right away. One that changes or deletes anything that is already there shows all of its SQL first, and only that runs. PostgreSQL and SQLite apply all of a design or none of it. MySQL and MariaDB save each line on its own, so if one fails, Pairbase tells you which ones ran. The draft is kept until you close Pairbase. Existing tables can't be deleted here.
- **Change.** Double-click a value, right-click a row or a column name for more, add a row, or press Select to choose rows to copy or delete. Nothing is saved until you have reviewed it, and "Changes" can undo it, with the same connection that made it. Closing the window with unsaved edits asks first.
- **SQL query** (all but MongoDB). Choose the **SQL** tab or right-click a table and choose **SQL query**. Use **Data** to return to the rows. The editor keeps existing SQL and offers row and count queries for the current table. Reads run immediately. Review and confirm a single write or schema statement before it runs. Pairbase cannot undo raw SQL changes. AI tools have no access to this editor. `EXPLAIN` works too, and `SHOW` where the database has it. While you type, it suggests keywords, functions, tables, columns and joins along foreign keys, by the rules of the database you are in. Tab or Enter takes one, Escape closes the list and Ctrl+Space opens it. Open a value to see all of it.
- **Lost connections.** Pairbase checks that a connection still answers before using it, and connects again if it doesn't. Anything slow has a Stop button, and a new search stops the one before it.
- **Save as CSV or JSON.** Up to 10,000 rows for one file.
- **Right-click** a table or database in the list. Refresh it, copy its name, see its properties, or save it as SQL with every row (all but MongoDB). Import a CSV or JSON file into a table (MongoDB takes only JSON), or truncate it: up to 10,000 rows, and both are reviewed first and can be undone. The SQL file leaves out functions, triggers and access rights; for SQLite it only leaves out virtual tables.

Passwords are kept in the Mac's keychain. Pairbase says so before it saves one, and you can choose not to save it or turn off "Remember passwords". The list of connections has no passwords in it. If you build it yourself, macOS asks again after every rebuild whether Pairbase can use the keychain, unless `APPLE_SIGNING_IDENTITY` in `.env` names your signing certificate.

## AI access

Claude Code, Claude Desktop, Codex, Antigravity and Cursor can read your databases and suggest changes through Pairbase. Under "AI access", connect the tool, then choose what it may do with each database: nothing (the default), only look, or suggest changes. A tool that may look can also read the whole structure at once, for example to explain a database or draw its ER diagram. If a connection shows every database on its server, set all of them at once, then change single ones under "Each database". Pairbase opens by itself when a tool needs it. Other tools that speak MCP can start `Pairbase.app/Contents/MacOS/Pairbase mcp`.

- **You decide.** When a tool suggests a change, Pairbase comes to the front and shows its reason, what can happen, and each row before and after (the first 200 if there are more). Deletes, changes to more than 10 rows, whole tables and emptied values are marked as risky. Nothing is saved until you approve it, and Changes can undo it.
- **Once, today or always.** Approving for longer covers the same tool, database, table, action and columns, up to as many rows at a time as you approved (at least 10) and ten times that in an hour. Anything else asks again, and a change to a whole table always does. Changes saved this way still show up in Changes. Take a permission back under "AI access".
- **Designing tables.** Off until you turn on "Let them design tables" for a connection where tools may suggest changes. Then a tool can create new tables without asking, and Pairbase tells you about it. Anything that changes or deletes what is already there opens as a draft on the diagram. You can edit that draft, and nothing runs before you have seen its SQL and applied it. New tables also ask if they have unusual types or defaults, share their name with a table in another schema, or come to more than 50 in an hour. The same goes for indexes: with a new table they are made at once, and on one that is already there you decide. Ask for what you need in your AI tool. It can't delete whole tables. Not for MongoDB.
- **What a tool can't do.** It has no way to approve, undo, run SQL, delete a table or see how you connect. Suggestions wait for an hour, ten at most, and three designs.

"Connect" adds Pairbase to the tool's own settings file and keeps a copy of the old one next to it. What you allow is kept in the keychain.

What this can't promise:

- Rows a tool reads may be sent to the company behind it.
- Tools say their own name, so another program running as you could use it, and with it a permission you gave.
- A tool that can run commands on your computer may find another way to your database, for example a password in a project file. Pairbase only guards its own door.

## How it connects

- **This computer.** Directly.
- **Online.** Always with SSL. The server's certificate is checked against the public authorities or your own CA file. "Encrypt only" skips that check. Client certificates work too. SSL can also be tested on its own, without signing in to the database.
- **Behind SSH.** Signs in with a key file, a password or the SSH agent, through one jump server if needed. SSL is off unless you turn it on in the SSL tab.

The first time Pairbase sees an SSH server, it stops and gives you the server's fingerprint to approve. After that it relies on `known_hosts`, like `ssh` does.

Not supported yet: SSH servers that want a second sign-in step, SSH certificates, client keys with a passphrase, and `mongodb+srv://` links behind SSH. `~/.ssh/config` is not read. Undo only works over the same route the change was made: the same address and the same SSH servers.

## How a change works

1. **Preview.** Pairbase reads the matching rows and shows each one before and after. Nothing is written.
2. **Apply.** Only approved rows are written, all or nothing. If any of them changed since the preview, nothing happens.
3. **Undo.** The old values go back, all or nothing. If someone edited those rows later, Pairbase stops instead of overwriting their work.

Undo records are kept on your computer. They contain copies of the changed rows, so only your user account can read them. They are encrypted with a key in your keychain, and you can delete them in Changes.

## What the row editor refuses

- Changes without a filter, unless all rows are asked for explicitly, and changes to more than 10,000 rows.
- Changes in PostgreSQL, MySQL, MariaDB and SQLite that would also write to other tables or rows, for example cascading deletes and logging triggers.
- PostgreSQL tables without a primary key, partitioned or inherited tables, views, and tables with row-level security or rewrite rules.
- MySQL and MariaDB tables without a primary key, tables with a trigger for that kind of change, views, and tables that InnoDB doesn't keep.
- SQLite tables without a primary key, views and virtual tables, and rows whose keys look the same but are kept as different types.
- MongoDB servers that are not replica sets, because all-or-nothing changes need one.
- Online databases without SSL, and SSH servers whose key has changed.

## What undo can't promise

- Columns the database keeps itself, such as an `updated_at` set by a trigger, may not go back. Pairbase lists them.
- Effects outside the tables, such as used-up sequence numbers, notifications, or a trigger that calls another service, are not detected or undone.
- In MySQL and MariaDB, a cascade into a table that your user can't see.
- If the connection drops during the final save, Pairbase says that the result is unclear. It can't yet work out which way it went.

## Tests

```bash
scripts/test.sh
```

This starts throwaway databases in a temporary folder and removes them afterwards. It needs Rust, Python 3, PostgreSQL, MySQL, MariaDB, MongoDB, OpenSSL and OpenSSH. To run only one part, add `postgres`, `mysql`, `mariadb`, `sqlite`, `mongo` or `connect` (SSL and SSH). Set `MONGOD` if `mongod` is not on your path.

## Releases

The installers are for macOS 14.5 or newer (Apple silicon and Intel in one app), Windows (x64) and Ubuntu 22.04 or newer (x64, as `.deb` and `.AppImage`). AI access doesn't work on Windows yet. The Windows installer isn't signed with a certificate, so Windows warns about it.

Pairbase looks for a new version on GitHub when it opens and every six hours. It asks once about each new version, and after that a small update button stays in the list on the left and at the top of the Dashboard. It installs one only when you choose "Update and restart", and only if it is signed with the project's update key.

To release a version, on the Mac that has the certificate and the keys:

1. Change `version` in `Cargo.toml`, run `cargo check` so that `Cargo.lock` follows, say what is new under `## <version>` in [`CHANGELOG.md`](CHANGELOG.md), and merge it into `main` with a pull request.
2. Get the merged `main`, tag it, for example `git tag v0.1.0`, and push the tag. GitHub then builds for Windows and Ubuntu.
3. Run `scripts/release.sh`. It builds and notarizes the Mac app, waits for GitHub's files, signs the updates and publishes the release. The website reads the release from GitHub, so it needs no change.

`scripts/release.sh mac` only builds the Mac app, into `target/release-files/`. The update key is `~/.tauri/pairbase.key`. Without it, installed apps can never be updated again, so keep a backup somewhere safe and never commit it.

## License

Apache 2.0. The database logos come from [Devicon](https://github.com/devicons/devicon) (MIT) and are trademarks of their owners.
