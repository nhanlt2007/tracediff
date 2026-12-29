# Security policy

Please report suspected vulnerabilities privately through
[GitHub Security Advisories](https://github.com/nhanlt2007/tracediff/security/advisories/new).
If private reporting is unavailable, ask for a private contact channel in a
public issue without disclosing the vulnerability. Include the affected version,
OS, Git version and a small reproduction with synthetic data. Support covers the
latest version on `main`.

## Trust boundaries

- Use trusted Git repositories and a trusted Git executable. Git configuration,
  attributes and filters can affect local execution. The verifier does not
  sandbox Git or protect against simultaneous filesystem changes.
- Only pass commands you trust to `--test` and `--lint`. They run with your
  privileges through the system shell, can change files and may use the network.
  Their output is discarded. Their command lines are recorded after filtering.
- The MCP tool inherits the server's working directory and database. It takes
  inline report text and cannot request shell commands, a different repository,
  output paths or an arbitrary report file.
- Treat receipts as sensitive. Local paths, claims and command strings can
  reveal project details. Secret detection is heuristic. Review reports before
  sharing them. Never include real credentials in fixtures, CLI arguments or
  reports. Revoke credentials exposed through a report.
- The SQLite file, WAL, shared memory and exported receipts are unencrypted.
  Keep them private and outside version control. Close writers before moving or
  backing up a database. Receipts are unsigned and can be edited by local users.
- Scans cover net Git changes. Ignored untracked files, binary contents, nested
  submodule contents and unrecognized languages can escape content checks.
  Use a dedicated secret scanner and review code before merging.
