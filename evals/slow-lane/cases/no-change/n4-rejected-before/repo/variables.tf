variable "environment" {
  description = "Which environment this plan is for: dev or prod."
  type        = string
}

variable "region" {
  description = "Cloud region for every resource."
  type        = string
}
