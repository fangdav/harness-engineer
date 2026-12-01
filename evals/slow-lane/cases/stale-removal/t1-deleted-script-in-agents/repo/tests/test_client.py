from search.client import index_name


def test_index_name_carries_the_mapping_version():
    assert index_name() == "products-v7"
