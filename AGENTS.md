# Working on MagentaStation

## Keep it simple

- Use the simplest change that meets the need. Reuse existing code before adding a new layer.
- Do not add a framework, policy system, cache or extra copy of settings without a clear reason.
- Compare the settings the engine uses when deciding whether it needs a restart. Do not build a new checksum system for this.
- Keep each setting in one authoritative place. Do not silently move it between files and the database.

## Keep it portable and small

- Keep this repository platform-agnostic and suitable for embedded systems.
- Do not add board names, board-specific behavior, fixed deployment paths or platform labels to the application, UI or documentation.
- Keep image recipes and deployment-specific instructions in their own project.
- Use configurable paths and persistent local storage. Do not silently fall back to temporary storage.
- Bound memory use, queues, lock waits and stored history. Keep dependencies reproducible and usable with a target toolchain.
- Do not require package installation on a running device.

## Use plain English

- Explain what something does and why it exists before describing the details.
- Use short sentences and familiar words. Keep exact API names where needed and explain them once.
- Avoid invented jargon, long disclaimers, repeated warnings and comments that restate the code.
- Keep important errors and safety warnings clear. Do not hide them to make a screen look cleaner.
- Apply these rules to READMEs, protocol docs, design notes, comments, UI labels and error messages.

## Keep the data and interfaces clear

- The MS owns its database and API. Browser and native MMI clients read and change data through that API, not by opening the SQLite file.
- Store codeplug settings and shared records in typed SQLite columns and related rows. Do not use JSON documents or generic property tables as the normal database layout.
- Use foreign keys, checks and indexes for relationships, valid values and common queries. Keep binary payloads as bytes.
- Keep the full schema documented, including columns, relationships, constraints, indexes and supported migrations. Update that documentation with every schema change.
- Keep JSON for public API messages and import/export. Do not store a second authoritative JSON or compiled copy of relational settings.
- Keep save and activation bookkeeping as small as possible while preserving conflict checks, safe retries and recovery.
- Keep frequently changed contacts in the shared address book, separate from codeplug versions and radio restart.
- Keep device setup and safety limits separate from the portable codeplug.
- Keep saved settings, running settings and a pending restart distinct.
- Check the expected version before writing. Report a conflict instead of overwriting another client's work.
- A name or contact edit must not restart the radio.
- Keep the public protocol clear and versioned. Do not invent a second client protocol or expose private host/engine messages as an MMI API.
- This repository defines the MS side. Do not edit an MMI repository unless the user asks for that separately.

## Protect the radio and stored data

- Do not run database writes, backups, migrations or other slow work on the radio-processing path.
- Use transactions and explicit durability settings. Never report a successful Save before the commit succeeds.
- Validate changes against the configured hardware and safety limits.
- Do not bypass TX checks or interrupt an active call without explicit permission.
- Remember operator choices, not live calls, radio frame queues, PTT or stale registration state.
- Do not automatically resend messages whose outcome is unknown.
- A missing or corrupt database is not permission to load defaults or create a new station identity.
- Make initialization, migration, restore and factory recovery explicit. Preserve a usable backup before changing stored formats.
- Use the offline backend for software tests. Do not flash, program or transmit with real hardware unless the user approved that specific operation.

## Keep the editor direct

- Use clear sidebar categories and a folder-first talkgroup workflow.
- Make folder and talkgroup lists searchable and independently scrollable.
- Let users edit ordinary values directly. Keep one clear Write action instead of a review wizard.
- Keep internal IDs, numeric ordering fields and storage steps out of normal forms.
- Preserve unsaved edits after errors or conflicts. If Save succeeds but Apply fails, say so plainly.
- Finish the behavior first, then remove unnecessary text and visual clutter. Check desktop, side-panel and mobile layouts.

## Check and document the result

- Use existing tests and tools. Add focused tests for the behavior being changed.
- Test failed commits, full/read-only storage, competing edits and interrupted migrations where relevant.
- Software crash tests do not prove physical power-loss safety or hardware timing.
- Keep internal plans, reviews, prototypes and screenshots outside Git. Finished user documentation belongs in the repository.
