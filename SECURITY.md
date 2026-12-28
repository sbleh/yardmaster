# Security policy

## Supported versions

Security fixes go into the latest release. Please update before reporting.

## Reporting a vulnerability

**Please do not open a public issue for security problems.**

Report them privately through GitHub: open the repository's **Security** tab and
choose **Report a vulnerability**. Include what you found, how to reproduce it,
and the impact you see.

You'll get an acknowledgement within a few days. We'll keep you updated while we
work on a fix and credit you in the release notes unless you'd rather not be named.

## Scope

Yardmaster is a desktop app that runs your own `git` and `gh` binaries on your
own repositories. Of particular interest:

- running commands or touching files outside what an action promises
  (e.g. through crafted branch names, remote URLs or repository content);
- leaking credentials, tokens or repository content;
- the update mechanism: macOS builds only install updates signed with the
  project's EdDSA key and notarized by Apple.

Problems in `git`, `gh` or your git configuration itself are out of scope; please
report those to the respective projects.
