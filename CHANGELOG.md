# Changelog

What is new in each version of Pairbase. The website shows this file at https://pairbase.onekazi.com/changelog/.

## 0.4.0

- Create tables in Pairbase, with their columns, primary key and links. Choose New table in the list, or right-click the diagram.
- Edit the diagram: change tables, drag a column onto another table to link them, and apply everything together. New tables are created right away. Anything that changes or deletes what is already there shows its SQL first. These changes can't be undone.
- Add and delete links between tables from Properties.
- Save a diagram as a PNG or SVG, or copy it as Mermaid text for GitHub and Notion.
- Right-click a table, a link or the empty space of the diagram for everything you can do there.
- AI tools can read how a whole database is built at once, including its indexes, for example to explain it or draw it.
- Let AI tools design tables, for each connection, in AI access. It is off at first. They can then create new tables, with links and indexes, without asking. Changes to existing tables open as a draft on the diagram, and you decide.
- Deleting an index now checks that it belongs to the table you are on, and a primary key can't be deleted this way.

## 0.3.0

- Change how a table is built from its new Properties tab: rename it, add, change and delete columns, and add and delete indexes. You see the exact SQL before it runs. These changes can't be undone.
- The SQL query screen suggests keywords, functions, tables, columns and joins while you type, and "Query table" starts a query for the table you are on.
- Try a sample database from the Dashboard, pin connections and label them as development, staging or production.
- Right-click a value or a column name for more actions, or press Select to choose rows to copy or delete.
- Choose what AI tools may see for each database on a server, and take back automatic approvals in AI access.
- Pairbase tells you before it saves a password in your keychain.

## 0.2.0

1 January 2027.

- Pairbase asks about each new version once, instead of showing a notice on the Dashboard.
- After that, a small update button stays in the list on the left and at the top of the Dashboard until you update.

## 0.1.0

31 December 2026. The first release, for macOS, Windows and Ubuntu.

- Connect to PostgreSQL, MySQL, MariaDB, SQLite and MongoDB with a URL, through SSL or behind SSH.
- Show all databases on a server under one connection.
- Preview, apply and undo changes to rows.
- AI access for Claude Code, Claude Desktop, Codex, Antigravity and Cursor.
- Properties of a table, and diagrams of a table or a whole database.
- Import CSV and JSON, truncate a table, and save as CSV, JSON or SQL.
