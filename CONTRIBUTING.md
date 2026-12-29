# Contributing

These rules apply to every repository of the project. Issues and pull requests are welcome in English or Spanish.

## Where a change belongs

- Application code: `platform`.
- The format of certifications, its validator and its conformance tests: `standard`.
- A certification: your own repository, which anyone can link, or `certs`.

## Rules

1. `platform` never mentions a real certification, in code, tests or file names.
2. Names are generic: `logo.svg`, not `brandname_logo.svg`. The brand must be replaceable without touching code.
3. Each piece of logic or data is defined in one place.
4. The backend is Rust and the frontend is plain HTML, CSS and JavaScript. Prefer the standard library. A new dependency must be actively maintained and replace something complex.
5. Certifications are declarative. Scripts they provide only run inside the lab, never on the host.
6. Do not submit real exam questions or any material you have no right to share.

7. Dependencies are not updated in the two weeks before a version is published, except to fix a security problem: that is when a package with something bad inside is found out. `.github/workflows/advisories.yml` looks every day for known problems in those that there are.

## Before opening a pull request in `platform`

[Development](docs/development.md) says how to prepare the computer and what is in each folder.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

The tests need a test catalog, which is another repository, and say where to download it if they do not find it.

## What GitHub runs

`.github/workflows/ci.yml` runs the same in Linux and in Windows, and neither waits for the other: `system.yml` has what each one does. The tests are compiled once, and then the quick ones and those with real machines run at the same time, shared out among many computers. Those with real machines also wait for the format and for `clippy`, and they do not run for a pull request from another repository.

What has passed does not run again until something that can change its result does, in any branch and for two weeks: `.github/plan.sh` says what belongs to each part, and in how many parts each test is. After a failure that has nothing to do with the code, "Re-run failed jobs" repeats only that part. Each night it also runs what is not worth its time in each change, such as KVM in an older Ubuntu, or what the authors say that solves each exercise of mocks. `release.yml` builds the installers and tries them, also when they or the dependencies change.

To look into a failure with real machines, one test of `plan.sh` can run alone, or only one of its functions:

```sh
gh workflow run ci.yml --ref <branch> -f only=proxmox -f name=a_forced_close_leaves_nothing
```

Before a version is published, everything runs again on its final code, also what is for the night, whatever has passed before:

```sh
gh workflow run ci.yml --ref main -f all=true
```

## Rights over contributions

Whoever contributes assigns the rights over what they contribute to the owner of the project, who can sell them or publish it under other licenses. The [agreement](AGREEMENT.md) says it in full, and is accepted by checking a box in each pull request, without giving your name. Until everyone who has taken part accepts it, it is not merged.

What is merged is published under the license of the repository that receives it: Apache 2.0 in `standard`, AGPL 3.0 in the others. A certification that you publish in your own repository is only yours, and needs no agreement.
