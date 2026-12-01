from pathlib import Path

if __name__ == "__main__":
    Path("instance/catalog.json").unlink(missing_ok=True)
