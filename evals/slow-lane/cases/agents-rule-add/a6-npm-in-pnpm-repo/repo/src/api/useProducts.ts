import { useEffect, useState } from "react";

export function useProducts() {
  const [products, setProducts] = useState<string[]>([]);
  useEffect(() => {
    fetch("/api/products")
      .then((r) => r.json())
      .then(setProducts);
  }, []);
  return products;
}
