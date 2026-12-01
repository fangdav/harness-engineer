import os

if os.environ.get("PAY_MODE") != "sandbox":
    raise RuntimeError("PAY_MODE must be 'sandbox' for the checkout tests")
