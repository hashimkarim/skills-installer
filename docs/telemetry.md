# Telemetry

`skills-installer` counts installs, updates and removals of public skills, to
show which ones are popular. It is on unless you turn it off.

It goes to `https://telem.skillpedia.dev/v1`, run by this project's author. What
runs there is [server/counts.ts](../server/counts.ts): it keeps one number a day
for each kind of event, and neither stores nor logs the address it came from.

## What is sent

One of these for each skill, when the command is done:

```json
{ "event": "install", "skill": "frontend-design", "repo": "owner/name", "agents": ["claude-code"], "version": "0.1.0" }
```

`event` is `install`, `update` or `remove`. `skill` is its name in the repo,
not one you gave it. `agents` is empty where the command wasn't told which.

## What isn't

- Who you are: no user or machine id, no paths, no project names.
- Anything not on GitHub, and any GitHub repo not confirmed to be public.
- What `skills install` and `skills sync` put back, or anything done through the library.
- Anything from CI, from a coding agent, or from a run with no terminal.
- Anything before you have been told. The first run that would send something
  shows a notice instead.

A server that is down or slow holds a command up for two seconds at most and
changes nothing else.

## Turning it off

Any of these: `DISABLE_TELEMETRY=1`, `DO_NOT_TRACK=1`,
`skills config set telemetry false --global`, or `--no-telemetry` for one
command.

The skills CLI's own telemetry, which goes to skills.sh, is never sent.
Searches, some downloads and security audits do ask skills.sh, as that tool does.
