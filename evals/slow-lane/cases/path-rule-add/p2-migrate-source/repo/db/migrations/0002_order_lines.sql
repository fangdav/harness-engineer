create table order_lines (order_id bigint references orders (id), sku text not null);
