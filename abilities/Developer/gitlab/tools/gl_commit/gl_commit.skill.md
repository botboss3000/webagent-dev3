# gl_commit

Commit the pulled sandbox folder with one GitLab commits call (`actions[]`). The app computes the change set, scans added lines for credentials, refuses a moved branch whose changes overlap (`stale_base`) and reports a protected branch (`branch_protected`). Nothing changed is `committed: false`. Never retry an uncertain commit; read the branch first.