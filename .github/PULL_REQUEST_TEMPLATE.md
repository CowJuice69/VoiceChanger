## Summary

<!-- What does this pull request change and why? Link related issues (e.g. "Fixes #123"). -->

## Type of change

- [ ] Bug fix
- [ ] New feature / improvement
- [ ] Documentation / community
- [ ] Release / packaging / CI
- [ ] Refactor or tests only

## Testing

- [ ] `cargo test -p vc-dsp -p vc-presets -p vc-audio -p vc-cable -p vc-neural -p vc-rvc -p vc-app` passes
- [ ] `cargo clippy -p vc-dsp -p vc-presets -p vc-audio -p vc-cable -p vc-neural -p vc-rvc -p vc-app --all-targets -- -D warnings` is clean
- [ ] UI changes are bilingual (English + Brazilian Portuguese) and were checked headlessly or described in this PR
- [ ] Docs updated for user-facing changes (`README.md`, `docs/TECHNICAL.md`, `CHANGELOG.md`)

## Checklist

- [ ] I added or updated tests where it makes sense.
- [ ] I did not add voice models or copyrighted audio; I only use voices I am allowed to use.
- [ ] If I added or updated a dependency, I regenerated `THIRD_PARTY_LICENSES.md` and updated `THIRD_PARTY_NOTICES.md` / `about.hbs` counts.
- [ ] I have read and agree to follow the [Code of Conduct](../CODE_OF_CONDUCT.md) and the [contributing guide](../CONTRIBUTING.md).
