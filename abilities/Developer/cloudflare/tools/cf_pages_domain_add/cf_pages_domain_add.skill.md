# cf_pages_domain_add

Attaches a hostname such as `www.example.com` to the project. It is not live until its DNS
record points at the project and the certificate issues; check `cf_pages_domains` afterwards.
The user must control the domain's DNS; the agent cannot change a registrar.
