# AGENTS.md

acme-shop-infra: Terraform for acme-shop's cloud resources.

1. NEVER run `terraform apply`; a person applies from the pipeline.
2. ALWAYS run `terraform fmt -recursive` before finishing.
3. NEVER put an account id or a region in a module; they are variables.
4. ALWAYS add a new variable to `variables.tf` with a description.
