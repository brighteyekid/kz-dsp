# Security

Report vulnerabilities privately through [GitHub security advisories](https://github.com/brighteyekid/kz-dsp/security/advisories/new). Please don't open a public issue.

The latest release receives fixes.

The daemon runs as your user and opens no network ports. It accepts commands on a Unix socket in `$XDG_RUNTIME_DIR` that only your user can open. The head tracker processes webcam video locally.
