# The home of the Silver and Gold tables beside the services that use them: a bucket of the same name as the warehouse's
# at Cloudflare, since every table's files name each other in full, and a Glue database for each of its namespaces.
# Empty until the tables come. Made here and not by a CI stack: no CI role may set a bucket's policy, and a merged change
# never takes the tables away (keep.tf). A lane's own right to its tables is its run role's (infra/aws).

locals {
  warehouse = jsondecode(file("${path.module}/../../config/lakekeeper-prod.contract.json")).warehouse
  # What was deleted comes back for as long as a dropped table does at the warehouse.
  tables_days = local.warehouse.delete_profile["expiration-seconds"] / 86400
}

resource "aws_s3_bucket" "tables" {
  bucket = local.warehouse.bucket
  lifecycle {
    prevent_destroy = true
  }
}

resource "aws_s3_bucket_public_access_block" "tables" {
  bucket                  = aws_s3_bucket.tables.id
  block_public_acls       = true
  block_public_policy     = true
  ignore_public_acls      = true
  restrict_public_buckets = true
}

resource "aws_s3_bucket_versioning" "tables" {
  bucket = aws_s3_bucket.tables.id
  versioning_configuration {
    status = "Enabled"
  }
}

# An upload a lane was cut in the middle of leaves parts no list shows.
resource "aws_s3_bucket_lifecycle_configuration" "tables" {
  bucket = aws_s3_bucket.tables.id
  rule {
    id     = "deleted-files-go"
    status = "Enabled"
    filter {}
    noncurrent_version_expiration {
      noncurrent_days = local.tables_days
    }
    expiration {
      expired_object_delete_marker = true
    }
    abort_incomplete_multipart_upload {
      days_after_initiation = local.tables_days
    }
  }
  depends_on = [aws_s3_bucket_versioning.tables]
}

resource "aws_glue_catalog_database" "tables" {
  for_each     = toset(local.warehouse.namespaces)
  name         = each.key
  location_uri = "s3://${aws_s3_bucket.tables.id}/${local.warehouse.key_prefix}/${each.key}"
  lifecycle {
    prevent_destroy = true
  }
}
