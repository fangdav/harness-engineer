import json
from pathlib import Path

CATALOG = [{"sku": "MUG-01", "title": "Acme mug"}, {"sku": "CAP-07", "title": "Acme cap"}]

if __name__ == "__main__":
    Path("instance").mkdir(exist_ok=True)
    Path("instance/catalog.json").write_text(json.dumps(CATALOG))
    print(f"loaded {len(CATALOG)} demo products")
