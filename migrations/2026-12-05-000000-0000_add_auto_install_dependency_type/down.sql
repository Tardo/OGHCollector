DELETE FROM dependency_module WHERE dependency_id IN (
    SELECT d.id FROM dependency d JOIN dependency_type t ON t.id = d.dependency_type_id
    WHERE t.name = 'auto_install');
DELETE FROM dependency WHERE dependency_type_id IN (
    SELECT id FROM dependency_type WHERE name = 'auto_install');
DELETE FROM dependency_type WHERE name = 'auto_install';
