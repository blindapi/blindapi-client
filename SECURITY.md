# Reporting a security problem

If you find a way for something private to leave the device, a way to weaken a key, or anything else that breaks what the [README](README.md) says, please tell us before you tell others.

**Write to: security@blindapi.ai**

Say which version you looked at (`blindapi --version`, or the commit), what you found and how to see it. A finding from a coding agent is welcome. Please check that it holds first, and say which part you ran and which part you only read.

Please don't test against accounts or data that aren't yours, and don't put the service under load.

What counts most:

- a page, a text or a saved detail reaching the service in a form it can read
- a secret key, or anything made from one except the public keys the README names, leaving the device in any way
- a service that lies getting a device to send something it should not, or to go past a limit on a key
- a reply's outcome showing in what the device sends next, beyond what the README says
- a published package that isn't what this source builds

The versions we fix are the newest ones on PyPI and npm.
