# gl_pull

Copy the project at a ref into `repos/gitlab/<group>/<name>@<ref>` and write the base manifest. Text files up to 512 KB are pulled; binary or larger files are skipped and never changed by `gl_commit`.