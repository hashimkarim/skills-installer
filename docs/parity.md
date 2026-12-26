# Parity with the skills CLI

The goal is the skills CLI's whole behaviour. It is ported in full for
release 1.12.2. This says how that is decided, what is covered and by which
cases, and the differences that are left.

## Rules

1. **The real tool decides.** A behaviour is ported when a case in
   `tests/*.e2e.ts` gives both programs the same arguments, files and answers
   from the web, and finds the same result. Reading the source is how to find
   out what to write, not proof that it matches.
2. **What isn't ported is refused by name.** Nothing is ignored in silence,
   because that does something other than what was asked for. What the tool
   itself ignores or refuses is ignored or refused here too.
3. **One release at a time.** `MATCHES` in `src/lib.rs` names the release this
   matches, and the cases run that release. Moving it is its own change: read
   the release's diff, then make the cases pass.
4. **Sameness covers files, modes, links, lock files, exit codes and what is
   printed**, `--json` and prompts included. A case that doesn't compare
   what is printed says why.
5. **Differences are listed here**, with a reason. An unlisted one is a bug.

## What is ported

Checked against the 1.12.2 package: every command and alias its `cli.mjs`
starts, every option its parsers take, every key of its config schema, every
variable it reads and everything its `index.mjs` exports.

| | What | Cases in `tests/` |
|---|---|---|
| Commands | `add` (`a`), `use`, `remove` (`rm`, `r`), `list` (`ls`), `find` (`search`, `f`, `s`), `update` (`upgrade`), `check`, `install` (`i`, `experimental_install`), `migrate`, `init`, `sync` (`experimental_sync`), `config`; `--help`, `--version`; the program under both its names, `skills` and `add-skill` | `commands`, `parity`, `update`, `install`, `migrate`, `config` |
| Options | All of them, short and long, also those `--help` leaves out: `--metadata`, `--include-internal`, `--no-include-internal`, `--project` for `list` | the same |
| Sources | GitHub in every spelling and under `GH_HOST`, GitLab, Azure, any git remote, submodules, private repos, local folders, websites with a `.well-known` index, downloads and archives, Notion | `sources`, `parity`, `environment` |
| Agents | All of the tool's agents: how each is found, where it keeps skills, Eve's subagents and frontmatter, and the agent that is running the command | `parity`, `environment`, `golden` |
| Settings | `skills.config.yaml` and `~/.config/skills/config.yaml`, all 18 keys, `config` keeping a file's comments | `config` |
| Files | `skills-lock.json`, the global lock, `.gitignore` | `parity`, `update`, `install` |
| Prompts | Every question, compared screen by screen as the same keys are typed, in several kinds of terminal | `prompts` |
| skills.sh | Search, snapshots, security audits and their warnings | `commands`, `audits`, `parity` |
| Environment | `ACCESSIBLE`, `AI_AGENT` and the other signs of an agent, `APPDATA`, `ASTRBOT_ROOT`, `AUTOHAND_HOME`, `CI` and its kin, `CI_JOB_TOKEN`, `CI_SERVER_URL`, `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `DISABLE_TELEMETRY`, `DO_NOT_TRACK`, `EDITOR`, `VISUAL`, `FLATPAK_XDG_CONFIG_HOME`, `FORCE_COLOR`, `NO_COLOR`, `TERM`, `GH_HOST`, `GH_TOKEN`, `GITHUB_TOKEN`, `GITLAB_TOKEN`, git's own, `GROK_HOME`, `HERMES_HOME`, `HERMES_DATA_DIR_SUFFIX`, `INSTALL_INTERNAL_SKILLS`, `LOCALAPPDATA`, `OPENCLAW_HOME`, `OPENCLAW_STATE_DIR`, `QWEN_HOME`, `REASONIX_HOME`, `SARVAM_HOME`, `VIBE_HOME`, `XDG_CONFIG_HOME`, `XDG_STATE_HOME`, and `SKILLS_` `API_URL`, `CLONE_CONCURRENCY`, `CLONE_TIMEOUT_MS`, `CONFIG`, `NO_CONFIG`, `DEBUG`, `DOWNLOAD_URL`, `DOWNLOAD_MAX_BYTES`, `EXTRACT_MAX_BYTES`, `EXTRACT_MAX_FILES` | `environment` and the rest |
| Library | `getSupportedAgents`, `detectAgents`, `loadConfig`, `resolveSource`, `installSkills`, `listSkills`, `removeSkills`, `searchSkills`, `version`, and the error codes, under Rust's spelling of their names | `library` |

A GitHub token goes to GitHub's API, and through git to GitHub, and to nobody
else: not to skills.sh, not to raw files, and not on to another host when an
answer redirects. A GitLab token goes through git to its own GitLab.
`environment` and `offline` check who was told.

CI runs the cases on Linux, macOS and Windows. The ones that need a Unix shell
or its file modes, such as Notion's, are left out on Windows, and say so.

## Differences

| Difference | Why | Ends with |
|---|---|---|
| **The tool's telemetry isn't sent**, by the commands or the library. The options and settings about it are taken: they decide whether audits are asked for, and turn off [this tool's own](telemetry.md) | This tool counts for itself | Stays |
| Only `skills` is installed. `skills aliases`, which the tool doesn't have, adds `add-skill` and this project's own names, and isn't in the help | Five names is a lot to put on somebody's computer | Stays |
| Hints and help say `skills …`, not `npx skills …` | There is no npm package | Stays |
| `--version` says `0.1.1 (matches skills 1.12.2)` | Both numbers matter | Stays |
| With no `git` to run, a GitHub repo comes from its tarball | The tool fails there. A tarball leaves out submodules and files marked `export-ignore` | Stays |
| On Windows, a program such as `git` or `ntn` is looked for on the `PATH` alone | The tool runs one that is in the current folder first, which may be somebody else's repo | Stays |
| An archive entry that goes through a link, or lands on an earlier entry, fails the install | It could otherwise write outside its folder | Stays |
| An error the tool doesn't expect has no stack trace, and wording that is Node's own (JSON that can't be read, a program that isn't there) is ours | They are the engine's words | Stays |
| A spinner writes nothing when the output isn't a terminal | The tool writes its frames into the file or pipe | Stays |
| `sync` lists what it did in a fixed order, and warnings about a skill's files come in one | The tool's order is whatever finished first | Stays |
| An audit from skills.sh without a `risk` is passed over | The tool crashes | Stays |
| YAML in a config file is read by YAML 1.2's core rules. Tags outside them, `%YAML 1.1` files and the parser's own warnings aren't handled | No setting needs them | Stays |
| The library takes no `telemetry` or `metadata` option, and values its types rule out have no error. A dropped source cleans up after itself, so `SKILLS_SOURCE_DISPOSED` can't happen | They would do nothing | Stays |
| The library's `add`, `list` and `update`, which other programs use, read no config file and ask for no audits | They were made for callers that decide those themselves | Stays |
