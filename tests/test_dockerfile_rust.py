from pathlib import Path

import yaml


ROOT = Path(__file__).resolve().parents[1]
COMPOSE_FILE = ROOT / "docker" / "docker-compose.yml"


def test_default_compose_uses_native_image_and_preserves_upgrade_volume() -> None:
    compose = yaml.safe_load(COMPOSE_FILE.read_text(encoding="utf-8"))
    service = compose["services"]["cccc"]

    assert service["build"]["dockerfile"] == "docker/Dockerfile"
    assert service["ports"] == ["127.0.0.1:${CCCC_PORT:-8848}:8848"]
    assert "cccc-data:/data" in service["volumes"]
    assert compose["volumes"]["cccc-data"]["external"] is True
