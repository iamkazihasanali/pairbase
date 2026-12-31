# Pairbase

Every version change needs a `## <version>` section in `CHANGELOG.md`, in the same commit that changes `version` in `Cargo.toml`. Write it for people who use the app: what they see or can do now, as plain paragraphs and bullet points, without a date. `scripts/release.sh` refuses to release without it and uses it as the release notes, which the website reads from GitHub and dates itself.
