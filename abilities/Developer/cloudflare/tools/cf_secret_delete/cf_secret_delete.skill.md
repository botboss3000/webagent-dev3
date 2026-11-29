# cf_secret_delete

Deletes one secret by name. `confirm_name` must equal the secret name. The Worker or Pages
deployment keeps running until its next deploy; code that needs the secret then fails until
it is set again.
