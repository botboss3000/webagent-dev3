# cf_r2_delete_bucket

Deletes an empty bucket. `confirm_name` must equal the bucket name. Cloudflare refuses a
non-empty bucket; empty it through the R2 S3 API first.
