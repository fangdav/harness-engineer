terraform {
  backend "s3" {
    bucket = "acme-shop-tfstate-example"
    key    = "staging/terraform.tfstate"
  }
}

module "storefront" {
  source = "./modules/storefront"
}
