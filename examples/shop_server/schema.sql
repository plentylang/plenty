create table stock (item text primary key, amount bigint not null);
create table sales (item text not null, sold timestamptz not null);
insert into stock values ('apple', 3), ('pear', 0);
