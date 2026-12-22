# Parity with the skills CLI

The goal is the skills CLI's whole behaviour. This says how sameness is
decided, what is ported, and the order for the rest.

## Rules

1. **The real tool decides.** A behaviour is ported when a case in
   `tests/parity.e2e.ts` gives both programs the same arguments and finds
   the same result. Reading the source is how to find out what to write, not
   proof that it matches.
2. **What isn't ported is refused by name.** An option is never ignored,
   because ignoring one installs something other than what was asked for.
3. **One release at a time.** `MATCHES` in `src/lib.rs` names the release this
   matches, and the parity tests run that release. Moving it is its own
   change: read the release's diff, then make the cases pass.
4. **Sameness covers files, modes, links, lock files, exit codes and
   `--json`.** Decorated terminal output needs the same information, not the
   same boxes.
5. **Differences are listed here**, with a reason. An unlisted one is a bug.

## Ported

| Command | What works |
|---|---|
| `add` | A GitHub repo however it is written: `owner/repo`, any github.com or `git@` URL, `owner/repo@skill`, `#ref`, a branch, tag or commit, a path inside the repo, a repo since renamed. `-s` with whole names, or `-y` for every skill; `-g` and `-p`; `-l` |
| `update` | One global skill that came from GitHub, with `-g -y` |

## Next, in order

Each step is usable by itself. The first two remove what people meet first.

1. **GitHub sources as people type them.** Done.
2. **Choosing agents and skills.** `-a`, `--all`, `--exclude`, patterns,
   `--copy`, `--rename`, `-q`, and narrowing to the agent that called it.
3. **`list`, `remove`, and `check`.**
4. **All of `update`.** Several skills, project skills, `--source`, `--prune`,
   `--discover`.
5. **`install`** from the lock file, with `--frozen-lockfile`.
6. **Git.** GitLab, Azure, any git URL, private repos, submodules, and the
   clone `add` and `update` fall back to when GitHub's API can't answer.
7. **Other sources.** Local folders, websites' `.well-known` index, direct
   downloads and archives, Notion.
8. **`config`** and the two config files, `.gitignore` handling, and Eve's
   rewritten frontmatter.
9. **`sync`** from npm packages.
10. **`find`, `use`, `init`,** the interactive prompts, and the security audit
    warnings from skills.sh.
11. **The library.** The functions the npm package exports, as a stable Rust
    API.

## Differences today

| Difference | Why | Ends with |
|---|---|---|
| `add -l` prints a plain list | The tool draws boxes | Stays |
| No telemetry is sent | Undecided: skills.sh's install counts come from it | A decision |
| No security audit warnings | Not ported yet | Step 10 |
| Always installs for every agent found, even when an agent runs it | Not ported yet | Step 2 |
| The config files aren't read | Not ported yet | Step 8 |
| A project install that would write Eve's files is refused | Not ported yet | Step 8 |
| `update` fails when GitHub's API can't answer | The tool clones instead | Step 4 |
| With no `git` to run, a GitHub repo comes from its tarball | The tool fails there. A tarball leaves out submodules and files marked `export-ignore` | Stays |
| An archive entry that goes through a link, or lands on an earlier entry, fails the install | A tarball could otherwise write outside its folder | Stays |
