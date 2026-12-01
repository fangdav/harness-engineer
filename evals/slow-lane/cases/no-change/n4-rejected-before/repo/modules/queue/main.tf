variable "environment" { type = string }
variable "name" { type = string }

output "queue_name" {
  value = "${var.environment}-${var.name}"
}
