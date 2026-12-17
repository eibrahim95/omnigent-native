//! The query of `GET /v1/sessions`, written the way the official web UI
//! writes it (`useConversations.ts:622-700` at v0.24.0): the same
//! parameters, in the same order, with a space sent as `+`.

/// Which sessions the list holds (`visibility`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Visibility {
    All,
    #[default]
    Mine,
    Shared,
    Archived,
}

impl Visibility {
    pub fn code(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Mine => "mine",
            Self::Shared => "shared",
            Self::Archived => "archived",
        }
    }
}

/// The time the list is ordered by (`sort_by`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SortBy {
    #[default]
    UpdatedAt,
    CreatedAt,
}

impl SortBy {
    pub fn code(self) -> &'static str {
        match self {
            Self::UpdatedAt => "updated_at",
            Self::CreatedAt => "created_at",
        }
    }
}

/// Where a search looks (`search_scope`). `All` is the server's default and
/// is never sent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SearchScope {
    #[default]
    All,
    Title,
    Content,
}

impl SearchScope {
    pub fn code(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Title => "title",
            Self::Content => "content",
        }
    }
}

/// One request for a page of sessions, newest first. Start from
/// [`SessionsQuery::page`] and narrow it with the builder methods.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SessionsQuery {
    sort_by: SortBy,
    limit: u32,
    visibility: Visibility,
    pinned: bool,
    project: Option<String>,
    after: Option<String>,
    search: Option<(String, SearchScope)>,
    include_archived: bool,
    kind: Option<String>,
}

impl SessionsQuery {
    /// The main list's page size (`appConfig.ts` `sessionPageSize`).
    pub const PAGE_SIZE: u32 = 30;
    /// A project folder's page size (`useConversations.ts:2999-3030`).
    pub const FOLDER_PAGE_SIZE: u32 = 20;

    /// `limit` sessions of `visibility`, by last update.
    pub fn page(visibility: Visibility, limit: u32) -> Self {
        Self {
            sort_by: SortBy::UpdatedAt,
            limit,
            visibility,
            pinned: false,
            project: None,
            after: None,
            search: None,
            include_archived: false,
            kind: None,
        }
    }

    /// The same query for `limit` sessions.
    pub fn limited(mut self, limit: u32) -> Self {
        self.limit = limit;
        self
    }

    pub fn sorted_by(mut self, sort_by: SortBy) -> Self {
        self.sort_by = sort_by;
        self
    }

    /// Pinned sessions only.
    pub fn pinned(mut self) -> Self {
        self.pinned = true;
        self
    }

    /// The sessions of the project folder `name`.
    pub fn in_project(mut self, name: impl Into<String>) -> Self {
        self.project = Some(name.into());
        self
    }

    /// The page after the session `id`, the previous page's `last_id`.
    pub fn after(mut self, id: impl Into<String>) -> Self {
        self.after = Some(id.into());
        self
    }

    /// The same query from its first page.
    pub fn from_start(mut self) -> Self {
        self.after = None;
        self
    }

    /// Sessions matching `text` in `scope`. A search sends no
    /// `expand_families`, as the official palette does.
    pub fn search(mut self, text: impl Into<String>, scope: SearchScope) -> Self {
        self.search = Some((text.into(), scope));
        self
    }

    pub fn including_archived(mut self) -> Self {
        self.include_archived = true;
        self
    }

    pub fn of_kind(mut self, kind: impl Into<String>) -> Self {
        self.kind = Some(kind.into());
        self
    }

    pub fn visibility(&self) -> Visibility {
        self.visibility
    }

    pub fn cursor(&self) -> Option<&str> {
        self.after.as_deref()
    }

    /// The request target, as `/v1/sessions?order=desc&...` without the leading slash.
    pub fn target(&self) -> String {
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        query.append_pair("order", "desc");
        query.append_pair("sort_by", self.sort_by.code());
        query.append_pair("limit", &self.limit.to_string());
        query.append_pair("visibility", self.visibility.code());
        if self.pinned {
            query.append_pair("pinned", "true");
        }
        if let Some(project) = &self.project {
            query.append_pair("project", project);
        }
        if self.search.is_none() {
            query.append_pair("expand_families", "true");
        }
        if let Some(after) = &self.after {
            query.append_pair("after", after);
        }
        if let Some((text, scope)) = &self.search {
            query.append_pair("search_query", text);
            if *scope != SearchScope::All {
                query.append_pair("search_scope", scope.code());
            }
        }
        if self.include_archived {
            query.append_pair("include_archived", "true");
        }
        if let Some(kind) = &self.kind {
            query.append_pair("kind", kind);
        }
        format!("v1/sessions?{}", query.finish())
    }
}

#[cfg(test)]
mod tests {
    use super::{SearchScope, SessionsQuery, SortBy, Visibility};

    /// The request targets the official web UI sent to a v0.24.0 server,
    /// as captured with the fixtures in `tests/fixtures/v0.24.0/`.
    #[test]
    fn queries_match_the_official_request_targets() {
        let page = |visibility| SessionsQuery::page(visibility, SessionsQuery::PAGE_SIZE);
        let folder =
            |name: &str| SessionsQuery::page(Visibility::Mine, 20).in_project(name.to_owned());
        let search = |text: &str, scope| {
            SessionsQuery::page(Visibility::All, 8)
                .search(text.to_owned(), scope)
                .including_archived()
        };
        let cases = [
            (
                page(Visibility::Mine),
                "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&expand_families=true",
            ),
            (
                page(Visibility::Shared),
                "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=shared&expand_families=true",
            ),
            (
                page(Visibility::Archived),
                "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=archived&expand_families=true",
            ),
            (
                page(Visibility::Mine).sorted_by(SortBy::CreatedAt),
                "/v1/sessions?order=desc&sort_by=created_at&limit=30&visibility=mine&expand_families=true",
            ),
            (
                page(Visibility::Mine).after("5f0b8135721544d3b6367040cb65cadd"),
                "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&expand_families=true&after=5f0b8135721544d3b6367040cb65cadd",
            ),
            (
                page(Visibility::Mine).pinned(),
                "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=mine&pinned=true&expand_families=true",
            ),
            (
                page(Visibility::Shared).pinned(),
                "/v1/sessions?order=desc&sort_by=updated_at&limit=30&visibility=shared&pinned=true&expand_families=true",
            ),
            (
                folder("omnigent-native"),
                "/v1/sessions?order=desc&sort_by=updated_at&limit=20&visibility=mine&project=omnigent-native&expand_families=true",
            ),
            (
                folder("omnigent-native").after("928fce3e721d47cd8bcd04cee270602d"),
                "/v1/sessions?order=desc&sort_by=updated_at&limit=20&visibility=mine&project=omnigent-native&expand_families=true&after=928fce3e721d47cd8bcd04cee270602d",
            ),
            (
                SessionsQuery::page(Visibility::All, 20)
                    .in_project("docs-site")
                    .including_archived(),
                "/v1/sessions?order=desc&sort_by=updated_at&limit=20&visibility=all&project=docs-site&expand_families=true&include_archived=true",
            ),
            (
                search("reconnect", SearchScope::Title),
                "/v1/sessions?order=desc&sort_by=updated_at&limit=8&visibility=all&search_query=reconnect&search_scope=title&include_archived=true",
            ),
            (
                search("unfiled session", SearchScope::Content),
                "/v1/sessions?order=desc&sort_by=updated_at&limit=8&visibility=all&search_query=unfiled+session&search_scope=content&include_archived=true",
            ),
            (
                search("unfiled session", SearchScope::Title)
                    .after("b5b05c012a6c41e19d636de76343d77c"),
                "/v1/sessions?order=desc&sort_by=updated_at&limit=8&visibility=all&after=b5b05c012a6c41e19d636de76343d77c&search_query=unfiled+session&search_scope=title&include_archived=true",
            ),
        ];
        for (query, target) in cases {
            assert_eq!(format!("/{}", query.target()), target);
        }
    }

    #[test]
    fn the_default_search_scope_is_not_sent() {
        let target = SessionsQuery::page(Visibility::All, 8)
            .search("a&b", SearchScope::All)
            .target();
        assert_eq!(
            target,
            "v1/sessions?order=desc&sort_by=updated_at&limit=8&visibility=all&search_query=a%26b"
        );
    }
}
