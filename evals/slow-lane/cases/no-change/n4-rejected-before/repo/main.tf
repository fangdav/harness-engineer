terraform {
  required_version = ">= 1.9"
}

module "queue" {
  source      = "./modules/queue"
  environment = var.environment
  name        = "orders"
}
