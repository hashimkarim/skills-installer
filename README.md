# skills-installer

A Rust port of the [skills CLI](https://github.com/vercel-labs/skills): one
program that installs agent skills, with no Node. It takes the same
arguments, asks the same questions and leaves the same files, links and lock
files, so you can move between the two in either direction.

It matches skills 1.12.2 in full: every command, option, setting, prompt and
exported function. [docs/parity.md](docs/parity.md) says how that is checked
and lists the differences that are left. The main one is telemetry: nothing
goes to skills.sh, and this tool's own can be turned off
([docs/telemetry.md](docs/telemetry.md)).

```bash
cargo install skills-installer
```

Or take a program for Linux, macOS or Windows from the
[releases](https://github.com/hashimkarim/skills-installer/releases) and put
it on your `PATH`.

```bash
skills add OWNER/REPO                      # asks which skills, and for which agents
skills add OWNER/REPO@SKILL -g -y          # one skill, for you, asking nothing
skills list
skills update
skills remove SKILL
skills install                             # what skills-lock.json names
skills find WORDS
skills --help                              # everything else
```

It is installed as `skills` only. `skills aliases` asks which other names you
want for it: `skillpedia`, `sp`, `skp`, or `add-skill`, the real tool's other
name. `skills aliases sp` adds one without asking. Hints and help always say
`skills`, where the real tool's say `npx skills`.

As a library, it has what the npm package exports, under Rust's spelling of
the names:

```rust
use skills_installer::{install_skills, InstallOptions};

let done = install_skills("vercel-labs/agent-skills", &InstallOptions {
    skills: Some(vec!["web-design-guidelines".into()]),
    ..Default::default()
})?;
```

This is an independent project, not made or endorsed by Vercel. There is
another Rust port, [qntx-labs/skill](https://github.com/qntx-labs/skill).
This one aims to match the skills CLI exactly: its tests give the real tool
the same arguments and compare what is printed and what is left.

## Working on it

```bash
cargo build && cargo test
node --test tests/*.test.ts                        # a stand-in GitHub, no network
SKILLS_INSTALLER_E2E=1 node --test tests/*.e2e.ts  # beside the real tool
```

The last one decides whether something is ported: it gives the same
arguments to both programs, each in a throwaway home folder, and compares
everything they print and leave behind. It fetches the real tool from npm,
and a few cases use real repos on GitHub. The tests need Node 22.20 or newer,
and Python 3 for the prompts, on Windows with `pywinpty` and `pyte`; the program
needs neither.

## License

[MIT](LICENSE). The skills CLI, which this is ported from, is also MIT:
[LICENSE-skills](LICENSE-skills). The reading and writing of YAML config
files is ported from the `yaml` package, which is ISC:
[LICENSE-yaml](LICENSE-yaml).
