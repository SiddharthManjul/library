//! Builds a `RequestCtx` from the database: the member's role, the scopes they can read right now,
//! and their tenant's plan. The gateway calls this after verifying an access token.
//!
//! Scope rules (README: Access scopes):
//! - a member reads the scopes they belong to;
//! - departments in the same fold share context, so members also read every non-sealed department
//!   in the folds of their non-sealed departments, and the fold itself;
//! - product leaders and the C-suite read every non-sealed scope (God's eye shows sealed scopes as
//!   summaries only, never their records), plus any sealed scope they belong to;
//! - sealed scopes (finance, legal, HR) are readable only by their own members.

use library_core::{
    DeviceId, ErrorCode, LibraryError, Plan, Principal, RequestCtx, Role, ScopeId, Taint, TenantId,
    TraceId, UserId,
};
use sqlx::{PgPool, Row};
use uuid::Uuid;

/// Resolves device permissions using the authorization database role.
pub struct PgPermissions {
    auth: PgPool,
}

impl PgPermissions {
    pub fn new(auth: PgPool) -> Self {
        Self { auth }
    }
}

impl library_core::PermissionResolver for PgPermissions {
    fn resolve(
        &self,
        user: UserId,
        tenant: TenantId,
        device: DeviceId,
    ) -> library_core::BoxFuture<'_, library_core::Result<RequestCtx>> {
        Box::pin(build_ctx(&self.auth, user, tenant, device))
    }
}

fn denied() -> LibraryError {
    LibraryError::new(ErrorCode::Unauthenticated, "Sign in again to continue.")
}

fn internal(_e: sqlx::Error) -> LibraryError {
    LibraryError::internal()
}

fn parse_role(s: &str) -> Option<Role> {
    Some(match s {
        "member" => Role::Member,
        "department_lead" => Role::DepartmentLead,
        "product_leader" => Role::ProductLeader,
        "c_suite" => Role::CSuite,
        "admin" => Role::Admin,
        _ => return None,
    })
}

fn parse_plan(s: &str) -> Plan {
    match s {
        "team" => Plan::Team,
        "business" => Plan::Business,
        "enterprise" => Plan::Enterprise,
        _ => Plan::Starter,
    }
}

/// Context for a signed-in member on a registered device. Fails with `Unauthenticated` when the
/// membership is gone or the device is unknown, revoked or belongs to someone else.
pub async fn build_ctx(
    auth: &PgPool,
    user: UserId,
    tenant: TenantId,
    device: DeviceId,
) -> Result<RequestCtx, LibraryError> {
    // One statement sees one committed snapshot, including when a device or grant changes
    // while a request is running. This path also runs before live updates reach the socket.
    let row = sqlx::query(
        "WITH own AS (
            SELECT s.id, s.sealed, s.fold_id, m.scope_role FROM scopes s
            JOIN scope_members m ON m.scope_id = s.id AND m.tenant_id = s.tenant_id
            WHERE s.tenant_id = $1 AND m.user_id = $2
         ), folds AS (SELECT fold_id FROM own WHERE fold_id IS NOT NULL AND NOT sealed)
         SELECT m.role, p.plan, EXISTS (SELECT 1 FROM own WHERE scope_role = 'lead') AS leads,
                ARRAY(
                    SELECT id FROM own
                    UNION
                    SELECT s.id FROM scopes s WHERE s.tenant_id = $1 AND NOT s.sealed AND
                        (m.role IN ('product_leader', 'c_suite')
                         OR s.fold_id IN (SELECT fold_id FROM folds)
                         OR s.id IN (SELECT fold_id FROM folds))
                    ORDER BY id
                ) AS scope_ids
         FROM memberships m
         JOIN devices d ON d.tenant_id = m.tenant_id AND d.user_id = m.user_id
         LEFT JOIN plans p ON p.tenant_id = m.tenant_id
         WHERE m.tenant_id = $1 AND m.user_id = $2 AND d.id = $3 AND d.revoked_at IS NULL",
    )
    .bind(tenant.0)
    .bind(user.0)
    .bind(device.0)
    .fetch_optional(auth)
    .await
    .map_err(internal)?
    .ok_or_else(denied)?;
    let membership_role = parse_role(row.get("role")).ok_or_else(denied)?;
    let mut roles = vec![membership_role];
    if row.get::<bool, _>("leads") && !roles.contains(&Role::DepartmentLead) {
        roles.push(Role::DepartmentLead);
    }
    let scopes = row
        .get::<Vec<Uuid>, _>("scope_ids")
        .into_iter()
        .map(ScopeId)
        .collect();
    let plan: Option<&str> = row.get("plan");

    Ok(RequestCtx {
        tenant_id: tenant,
        principal: Principal::User { user_id: user },
        roles,
        scopes,
        plan: plan.map(parse_plan).unwrap_or(Plan::Starter),
        taint: Taint::Clean,
        trace_id: TraceId::new(),
        device_id: Some(device),
    })
}
