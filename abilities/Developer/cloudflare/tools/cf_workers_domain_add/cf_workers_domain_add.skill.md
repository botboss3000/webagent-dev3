# cf_workers_domain_add

Attaches `hostname` to the script's production environment in the zone `zone_id` (32 hex).
The hostname must be in that zone. DNS and the certificate are handled by Cloudflare for
this kind of domain; check `cf_workers_domains` after adding.
