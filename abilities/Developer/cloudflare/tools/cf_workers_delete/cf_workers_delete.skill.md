# cf_workers_delete

Deletes the script and its deployments; routes and custom domains pointing at it stop
working. `confirm_name` must equal the Worker name. Read the routes first and offer
removing them instead when the user only wants to stop traffic.
