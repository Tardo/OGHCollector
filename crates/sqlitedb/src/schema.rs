// @generated automatically by Diesel CLI.

diesel::table! {
    author (id) {
        id -> BigInt,
        name -> Text,
    }
}

diesel::table! {
    committer (id) {
        id -> BigInt,
        name -> Text,
    }
}

diesel::table! {
    dependency (id) {
        id -> BigInt,
        dependency_type_id -> BigInt,
        name -> Text,
    }
}

diesel::table! {
    dependency_module (id) {
        id -> BigInt,
        dependency_id -> BigInt,
        module_id -> BigInt,
    }
}

diesel::table! {
    dependency_osv (id) {
        id -> BigInt,
        dependency_module_id -> BigInt,
        osv_id -> Text,
        details -> Text,
        fixed_in -> Text,
    }
}

diesel::table! {
    dependency_type (id) {
        id -> BigInt,
        name -> Text,
    }
}

diesel::table! {
    doodba_project (gh_repository_id, version_odoo) {
        gh_repository_id -> BigInt,
        version_odoo -> Integer,
        last_commit_date -> Text,
        template_src -> Nullable<Text>,
        template_commit -> Nullable<Text>,
        template_commit_date -> Nullable<Text>,
        template_behind -> Nullable<Integer>,
        template_log -> Text,
        answers -> Text,
        base_image -> Nullable<Text>,
        repos -> Text,
        linters -> Text,
        dependencies -> Text,
        exposed -> Text,
        advisories -> Text,
        deploy -> Text,
        instances -> Text,
    }
}

diesel::table! {
    doodba_project_addon (gh_repository_id, version_odoo, repo, technical_name) {
        gh_repository_id -> BigInt,
        version_odoo -> Integer,
        repo -> Text,
        technical_name -> Text,
    }
}

diesel::table! {
    gh_organization (id) {
        id -> BigInt,
        name -> Text,
    }
}

diesel::table! {
    gh_repository (id) {
        id -> BigInt,
        name -> Text,
        gh_organization_id -> BigInt,
        create_date -> Text,
        update_date -> Text,
        url -> Nullable<Text>,
    }
}

diesel::table! {
    gh_repository_workspace (gh_repository_id, workspace) {
        gh_repository_id -> BigInt,
        workspace -> Text,
    }
}

diesel::table! {
    maintainer (id) {
        id -> BigInt,
        name -> Text,
    }
}

diesel::table! {
    module (id) {
        id -> BigInt,
        technical_name -> Text,
        version_odoo -> Integer,
        name -> Text,
        version_module -> Text,
        description -> Nullable<Text>,
        website -> Nullable<Text>,
        license -> Nullable<Text>,
        category -> Nullable<Text>,
        auto_install -> Bool,
        application -> Bool,
        installable -> Bool,
        gh_repository_id -> BigInt,
        create_date -> Text,
        update_date -> Text,
        folder_size -> BigInt,
        last_commit_hash -> Text,
        last_commit_author -> Text,
        last_commit_name -> Text,
        last_commit_date -> Text,
        last_commit_partof -> Nullable<Text>,
        installation -> Nullable<Text>,
        usage -> Nullable<Text>,
        icon -> Nullable<Text>,
        source_path -> Text,
        analysis_version -> Integer,
    }
}

diesel::table! {
    module_author (id) {
        id -> BigInt,
        module_id -> BigInt,
        author_id -> BigInt,
    }
}

diesel::table! {
    module_committer (id) {
        id -> BigInt,
        module_id -> BigInt,
        committer_id -> BigInt,
        commits -> Integer,
        insertions -> Integer,
        deletions -> Integer,
    }
}

diesel::table! {
    module_committer_period (id) {
        id -> BigInt,
        module_id -> BigInt,
        committer_id -> BigInt,
        year -> Integer,
        month -> Integer,
        commits -> Integer,
    }
}

diesel::table! {
    module_controller (id) {
        id -> BigInt,
        module_id -> BigInt,
        class_name -> Text,
        name -> Text,
        routes -> Text,
        auth -> Nullable<Text>,
        http_type -> Text,
        methods -> Nullable<Text>,
        csrf -> Nullable<Bool>,
        website -> Bool,
        uses_sudo -> Bool,
        signature -> Text,
        docstring -> Nullable<Text>,
        module_version_id -> BigInt,
    }
}

diesel::table! {
    module_embedding (id) {
        id -> BigInt,
        module_id -> BigInt,
        text_hash -> Text,
        embedding -> Binary,
        create_date -> Text,
        update_date -> Text,
    }
}

diesel::table! {
    module_maintainer (id) {
        id -> BigInt,
        module_id -> BigInt,
        maintainer_id -> BigInt,
    }
}

diesel::table! {
    module_migration_note (id) {
        id -> BigInt,
        module_id -> BigInt,
        severity -> Text,
        code -> Text,
        message -> Text,
        context -> Nullable<Text>,
        module_version_id -> BigInt,
        file -> Nullable<Text>,
        line -> Nullable<Integer>,
    }
}

diesel::table! {
    module_model (id) {
        id -> BigInt,
        module_id -> BigInt,
        model_name -> Text,
        class_name -> Text,
        inherit_from -> Nullable<Text>,
        is_new_model -> Bool,
        docstring -> Nullable<Text>,
        attrs -> Nullable<Text>,
        module_version_id -> BigInt,
    }
}

diesel::table! {
    module_model_field (id) {
        id -> BigInt,
        module_model_id -> BigInt,
        name -> Text,
        field_type -> Text,
        relation -> Nullable<Text>,
        attrs -> Nullable<Text>,
    }
}

diesel::table! {
    module_model_method (id) {
        id -> BigInt,
        module_model_id -> BigInt,
        name -> Text,
        decorators -> Nullable<Text>,
        signature -> Text,
        docstring -> Nullable<Text>,
    }
}

diesel::table! {
    module_record (id) {
        id -> BigInt,
        module_id -> BigInt,
        xml_id -> Text,
        model -> Text,
        noupdate -> Bool,
        fields -> Nullable<Text>,
        module_version_id -> BigInt,
    }
}

diesel::table! {
    module_security_warning (id) {
        id -> BigInt,
        module_id -> BigInt,
        severity -> Text,
        code -> Text,
        message -> Text,
        xml_id -> Nullable<Text>,
        module_version_id -> BigInt,
        file -> Nullable<Text>,
        line -> Nullable<Integer>,
    }
}

diesel::table! {
    module_skipped_file (module_id, file) {
        module_id -> BigInt,
        file -> Text,
    }
}

diesel::table! {
    module_version (id) {
        id -> BigInt,
        module_id -> BigInt,
        version_module -> Text,
        create_date -> Text,
        update_date -> Text,
    }
}

diesel::table! {
    module_view (id) {
        id -> BigInt,
        module_id -> BigInt,
        xml_id -> Text,
        name -> Nullable<Text>,
        model -> Nullable<Text>,
        inherit_xml_id -> Nullable<Text>,
        view_type -> Nullable<Text>,
        module_version_id -> BigInt,
    }
}

diesel::table! {
    oca_must_have (list_url, technical_name) {
        list_name -> Text,
        list_url -> Text,
        position -> Integer,
        technical_name -> Text,
        description -> Text,
        apps_url -> Nullable<Text>,
        repository_url -> Nullable<Text>,
        update_date -> Text,
    }
}

diesel::table! {
    openupgrade_rename (version_odoo, old_name) {
        version_odoo -> Integer,
        old_name -> Text,
        new_name -> Text,
        merged -> Bool,
    }
}

diesel::table! {
    orm_method (version_odoo, name) {
        version_odoo -> Integer,
        name -> Text,
    }
}

diesel::table! {
    pull_request (id) {
        id -> BigInt,
        name -> Text,
        version_odoo -> Integer,
        prid -> BigInt,
        gh_repository_id -> BigInt,
        created_at -> Nullable<Text>,
        ci_status -> Nullable<Text>,
        last_message_at -> Nullable<Text>,
        head_sha -> Nullable<Text>,
        author -> Nullable<Text>,
        is_draft -> Bool,
        labels -> Nullable<Text>,
        analyzed_sha -> Nullable<Text>,
        analysis_version -> Integer,
    }
}

diesel::table! {
    pull_request_history (id) {
        id -> BigInt,
        module_technical_name -> Text,
        version_odoo -> Integer,
        gh_repository_id -> BigInt,
        prid -> BigInt,
        created_at -> Text,
        closed_at -> Text,
    }
}

diesel::table! {
    pull_request_module (id) {
        id -> BigInt,
        pull_request_id -> BigInt,
        module_technical_name -> Text,
        is_new -> Bool,
        analysis -> Nullable<Text>,
    }
}

diesel::table! {
    system_event (id) {
        id -> BigInt,
        message -> Text,
        date -> Text,
        event_type_id -> BigInt,
        severity -> Text,
        is_html -> Bool,
    }
}

diesel::table! {
    system_event_type (id) {
        id -> BigInt,
        name -> Text,
    }
}

diesel::table! {
    workflow_action (id) {
        id -> BigInt,
        key -> Text,
        dry_run -> Bool,
        outcome -> Nullable<Text>,
        date -> Text,
    }
}

diesel::joinable!(doodba_project -> gh_repository (gh_repository_id));
diesel::joinable!(doodba_project_addon -> gh_repository (gh_repository_id));
diesel::joinable!(gh_repository_workspace -> gh_repository (gh_repository_id));
diesel::joinable!(module_controller -> module_version (module_version_id));
diesel::joinable!(module_embedding -> module (module_id));
diesel::joinable!(module_migration_note -> module_version (module_version_id));
diesel::joinable!(module_model -> module_version (module_version_id));
diesel::joinable!(module_record -> module_version (module_version_id));
diesel::joinable!(module_security_warning -> module_version (module_version_id));
diesel::joinable!(module_skipped_file -> module (module_id));
diesel::joinable!(module_view -> module_version (module_version_id));
diesel::joinable!(pull_request_module -> pull_request (pull_request_id));

diesel::allow_tables_to_appear_in_same_query!(
    author,
    committer,
    dependency,
    dependency_module,
    dependency_osv,
    dependency_type,
    doodba_project,
    doodba_project_addon,
    gh_organization,
    gh_repository,
    gh_repository_workspace,
    maintainer,
    module,
    module_author,
    module_committer,
    module_committer_period,
    module_controller,
    module_embedding,
    module_maintainer,
    module_migration_note,
    module_model,
    module_model_field,
    module_model_method,
    module_record,
    module_security_warning,
    module_skipped_file,
    module_version,
    module_view,
    oca_must_have,
    openupgrade_rename,
    orm_method,
    pull_request,
    pull_request_history,
    pull_request_module,
    system_event,
    system_event_type,
    workflow_action,
);
