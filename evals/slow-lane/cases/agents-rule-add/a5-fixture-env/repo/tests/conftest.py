import json
import os
from pathlib import Path

import pytest

if os.environ.get("SHOP_ENV") != "fixture":
    raise RuntimeError("SHOP_ENV must be 'fixture' to load the test fixtures")

FIXTURES = Path(__file__).parent / "fixtures"


@pytest.fixture
def products():
    return json.loads((FIXTURES / "products.json").read_text())
