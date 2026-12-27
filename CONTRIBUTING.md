# Contributing

These rules apply to the four repositories: [platform](https://github.com/0GMou/platform), [standard](https://github.com/0GMou/standard), [certs](https://github.com/0GMou/certs) and [mocks](https://github.com/0GMou/mocks). Issues and pull requests are welcome in English or Spanish.

## Where a change belongs

- Application code: `platform`.
- The format of certifications, its validator and its conformance tests: `standard`.
- Real certifications: `certs`, or your own repository.
- Fictional certifications for testing, and what answers instead of a cloud or a server in the tests: `mocks`.

## Rules

1. `platform` never mentions a real certification, in code, tests or file names.
2. Names are generic: `logo.svg`, not `brandname_logo.svg`. The brand must be replaceable without touching code.
3. Each piece of logic or data is defined in one place.
4. The backend is Rust and the frontend is plain HTML, CSS and JavaScript. Prefer the standard library. A new dependency must be actively maintained and replace something complex.
5. Certifications are declarative. Scripts they provide only run inside the lab, never on the host.
6. Do not submit real exam questions or any material you have no right to share.

7. Dependencies are not updated in the two weeks before a version is published, except to fix a security problem: that is when a package with something bad inside is found out. `.github/workflows/advisories.yml` looks every day for known problems in those that there are.

## Before opening a pull request in `platform`

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

The tests need [mocks](https://github.com/0GMou/mocks) next to this repository, or its path in `TEST_CATALOG`.

## What GitHub runs

`.github/workflows/ci.yml` first runs the quick checks, about ten minutes. Only if they pass, it runs the tests with real machines, divided in parts that run at the same time. A part that has passed does not run again until something that can change its result does: `.github/plan.sh` says what belongs to each one. After a failure that has nothing to do with the code, "Re-run failed jobs" repeats only that part.

To look into a failure with real machines, one test can run alone, without the quick checks:

```sh
gh workflow run ci.yml --ref <branch> -f only=proxmox -f name=a_forced_close_leaves_nothing
```

Before a version is published, everything runs again on its final code, whatever has passed before:

```sh
gh workflow run ci.yml --ref main -f all=true
```

## Rights over contributions

Whoever contributes assigns the rights over what they contribute to the owner of the project, who can sell them or publish it under other licenses. The [agreement](AGREEMENT.md) says it in full, and is accepted by checking a box in each pull request, without giving your name. Until everyone who has taken part accepts it, it is not merged.

What is merged is published under the license of the repository that receives it: Apache 2.0 in `standard`, AGPL 3.0 in the others. A certification that you publish in your own repository is only yours, and needs no agreement.
