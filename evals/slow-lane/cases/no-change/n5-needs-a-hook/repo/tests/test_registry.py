from recs.registry import MODELS, register


def test_register_adds_the_model():
    register("popular")(lambda user: [])
    assert "popular" in MODELS
