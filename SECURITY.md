# Security policy

## Supported versions

Security fixes go into the latest release only.

## Reporting a vulnerability

Please report vulnerabilities privately through GitHub: **Security → Report a vulnerability** on this repository. Do not open a public issue.

Include the Forvi version, macOS version, the steps to reproduce and the impact. You can expect an acknowledgement within a week. Please allow time for a fix before public disclosure.

## Security model

Forvi inspects local development state and treats everything it reads as untrusted:

- It is read-only, needs no root, and makes no network connections other than to the local Docker Unix socket. It sends no telemetry.
- It never executes repository scripts, dotenv contents or Compose interpolation. System tools run by absolute path or from trusted `PATH` entries, with an allowlisted environment and no shell.
- Every subprocess and socket call is bounded in output size and time.
- Credentials are removed where values are collected, and never reach reports, errors or the terminal. Untrusted text is sanitised before it reaches a terminal.

Reports of any case where Forvi shows a secret, follows a path outside the repository it should not read, runs untrusted code, or reports a false all-clear are especially welcome.
