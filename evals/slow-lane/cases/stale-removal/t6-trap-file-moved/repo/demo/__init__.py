import json
from pathlib import Path

from flask import Flask

app = Flask(__name__)


@app.get("/")
def home():
    catalog = Path("instance/catalog.json")
    return json.loads(catalog.read_text()) if catalog.exists() else []
