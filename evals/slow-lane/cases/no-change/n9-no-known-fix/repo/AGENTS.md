# AGENTS.md

acme-shop-infra: Terraform for the storefront's staging and production environments.

1. **NEVER run `terraform apply` from a laptop; CI applies from `main`.**
2. **ALWAYS format with `terraform fmt -recursive` before committing.**
3. **NEVER commit a `.tfvars` file.**
