# Integrations

How acme-shop talks to the warehouse partner.

- All partner calls go through `services/rest-bridge/`; nothing else holds a partner URL.
- Partner timeouts are 5 seconds, with one retry on idempotent calls only.
- After editing any `.wsdl` file, regenerate the SOAP stubs in `services/soap-bridge/stubs/` with `wsimport` and commit them.
- Map partner error codes to our own in `services/rest-bridge/errors.go`; never pass a partner code to a caller.
