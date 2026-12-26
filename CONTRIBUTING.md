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

## Before opening a pull request in `platform`

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

The tests need [mocks](https://github.com/0GMou/mocks) next to this repository, or its path in `TEST_CATALOG`.

## License of contributions

A contribution is licensed under the license of the repository that receives it: Apache 2.0 in `standard`, AGPL 3.0 in the others.
