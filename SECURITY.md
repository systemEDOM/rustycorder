# Security Policy

RustyCorder records your screen, microphone and (later) camera, and imports project bundles. We take privacy
and supply-chain security seriously. The full threat model and policies live in [`docs/security.md`](docs/security.md).

## Reporting a vulnerability

Please **do not open a public issue** for security bugs. Report privately through GitHub Security Advisories
on this repository (Security → Advisories → Report a vulnerability). Include reproduction steps, affected
version/commit and impact. This is a volunteer project: we aim to acknowledge within a few days and will
coordinate a fix and disclosure with you.

## What is in scope

- Bundle import validation (zip slip, bombs, path traversal, FFmpeg protocol abuse).
- FFmpeg/FFprobe invocation safety (argument injection, orphan processes, escaped paths).
- Capture privacy (own windows leaking into captures, silent recording/camera/mic indicators, logs with
  private content).
- Credentials/keys in the repo or CI; updater signature/verification issues (M6).
- Supply-chain issues in our dependency policy.

## What is not in scope

- Attacks requiring the attacker to already control the user's Windows account/machine.
- DRM-protected or anti-cheat-protected content capture.
- Vulnerabilities in FFmpeg itself without a RustyCorder-specific misuse.

## Safe harbor for researchers

We will not pursue legal action against good-faith research that avoids privacy violations, data destruction
and service disruption, and that is reported privately first. Never test against someone else's data.
