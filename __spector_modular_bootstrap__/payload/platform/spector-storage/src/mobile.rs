//! Single-transaction passenger booking, scoped to a sandbox pairing.
use crate::{
    pricing::{mode, tariff},
    trip::{clock, journal, load, persist_transition},
    PostgresStore,
};
use async_trait::async_trait;
use spector_core::RuntimeMode;
use spector_mobile::*;
use spector_pricing::{self as fare, AcceptRequest, FareError, PolicySource, Quote};
use spector_trip::{Action, CancellationReason, Command, NewTrip, Trip, TripState};
use sqlx::{types::Json, PgConnection};
use uuid::Uuid;

fn err(e: sqlx::Error) -> FareError {
    FareError::from(crate::trip::error(e))
}
async fn lock(conn: &mut PgConnection, o: Owner) -> Result<(), FareError> {
    if mode(conn).await? != RuntimeMode::Sandbox {
        return Err(FareError::ApprovalRequired);
    }
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,0))")
        .bind(format!("mobile:{}:{}", o.tenant.as_uuid(), o.session))
        .execute(conn)
        .await
        .map_err(err)?;
    Ok(())
}
async fn find(conn: &mut PgConnection, o: Owner, trip: Uuid) -> Result<Booking, FareError> {
    let (booking_id, quote, mobility_policy_id): (Uuid,Json<Quote>,Option<Uuid>) = sqlx::query_as("SELECT b.booking_id,f.quote,a.mobility_policy_id FROM spector_mobile_bookings b JOIN spector_fare_quotes f USING(tenant_id,trip_id,quote_id) JOIN spector_mobile_offers a ON a.tenant_id=b.tenant_id AND a.session_id=b.session_id AND a.quote_id=b.quote_id WHERE b.tenant_id=$1 AND b.session_id=$2 AND b.trip_id=$3")
        .bind(o.tenant.as_uuid()).bind(o.session).bind(trip).fetch_optional(&mut *conn).await.map_err(err)?.ok_or(FareError::NotFound)?;
    Ok(Booking {
        booking_id,
        mobility_policy_id,
        quote: quote.0,
        trip: load(conn, o.tenant.as_uuid(), trip, false).await?,
    })
}
async fn active_id(conn: &mut PgConnection, o: Owner) -> Result<Option<Uuid>, FareError> {
    sqlx::query_scalar("SELECT b.trip_id FROM spector_mobile_bookings b JOIN spector_trips t ON t.tenant_id=b.tenant_id AND t.id=b.trip_id WHERE b.tenant_id=$1 AND b.session_id=$2 AND t.state NOT IN ('completed','cancelled','aborted') LIMIT 1")
        .bind(o.tenant.as_uuid()).bind(o.session).fetch_optional(conn).await.map_err(err)
}
#[async_trait]
impl MobileStore for PostgresStore {
    async fn mobile_offers(&self, o: Owner, offers: Vec<Offer>) -> Result<(), FareError> {
        if offers.is_empty() || offers.len() > 4 {
            return Err(FareError::Invalid("invalid offer count"));
        }
        let t = o.tenant.as_uuid();
        let mut tx = self.pool.begin().await.map_err(err)?;
        lock(&mut tx, o).await?;
        let now = clock(&mut tx).await?;
        // Keep accepted offers for audit; bound pending offers and clear expiry.
        sqlx::query("DELETE FROM spector_mobile_offers a WHERE tenant_id=$1 AND session_id=$2 AND expires_at_ms<=$3 AND NOT EXISTS(SELECT 1 FROM spector_mobile_bookings b WHERE b.tenant_id=a.tenant_id AND b.session_id=a.session_id AND b.quote_id=a.quote_id)")
            .bind(t).bind(o.session).bind(now).execute(&mut *tx).await.map_err(err)?;
        let pending:i64=sqlx::query_scalar("SELECT count(*) FROM spector_mobile_offers a WHERE tenant_id=$1 AND session_id=$2 AND NOT EXISTS(SELECT 1 FROM spector_mobile_bookings b WHERE b.tenant_id=a.tenant_id AND b.session_id=a.session_id AND b.quote_id=a.quote_id)")
            .bind(t).bind(o.session).fetch_one(&mut *tx).await.map_err(err)?;
        if pending + offers.len() as i64 > 40 {
            return Err(FareError::Unavailable);
        }
        for a in offers {
            if a.quote.expires_at_ms <= now
                || a.quote.trip_id != a.request.id
                || !a.quote.binding_upfront
            {
                return Err(FareError::Conflict);
            }
            sqlx::query("INSERT INTO spector_mobile_offers(tenant_id,session_id,quote_id,expires_at_ms,request,quote,mobility_policy_id) VALUES($1,$2,$3,$4,$5,$6,$7)")
                .bind(t).bind(o.session).bind(a.quote.request.quote_id).bind(a.quote.expires_at_ms).bind(Json(a.request)).bind(Json(a.quote)).bind(a.mobility_policy_id).execute(&mut *tx).await.map_err(err)?;
        }
        tx.commit().await.map_err(err)
    }
    async fn mobile_book(
        &self,
        o: Owner,
        r: Book,
        allowed: &[Uuid],
        allowed_mobility: &[Uuid],
    ) -> Result<Booking, FareError> {
        if r.booking_id.is_nil() || r.quote_id.is_nil() {
            return Err(FareError::Invalid("nil booking ID"));
        }
        let t = o.tenant.as_uuid();
        let mut tx = self.pool.begin().await.map_err(err)?;
        lock(&mut tx, o).await?;
        if let Some(id)=sqlx::query_scalar::<_,Uuid>("SELECT trip_id FROM spector_mobile_bookings WHERE tenant_id=$1 AND session_id=$2 AND booking_id=$3")
            .bind(t).bind(o.session).bind(r.booking_id).fetch_optional(&mut *tx).await.map_err(err)? {
            let b=find(&mut tx,o,id).await?;
            if b.quote.request.quote_id!=r.quote_id || b.quote.breakdown.total_halalas!=r.expected_total_halalas{return Err(FareError::Conflict);}
            tx.commit().await.map_err(err)?;return Ok(b);
        }
        if active_id(&mut tx, o).await?.is_some() {
            return Err(FareError::Conflict);
        }
        let (request,quote,mobility_policy_id):(Json<NewTrip>,Json<Quote>,Option<Uuid>)=sqlx::query_as("SELECT request,quote,mobility_policy_id FROM spector_mobile_offers WHERE tenant_id=$1 AND session_id=$2 AND quote_id=$3")
            .bind(t).bind(o.session).bind(r.quote_id).fetch_optional(&mut *tx).await.map_err(err)?.ok_or(FareError::NotFound)?;
        let q = quote.0;
        if q.breakdown.total_halalas != r.expected_total_halalas
            || !allowed.contains(&q.tariff.id)
            || mobility_policy_id.is_some_and(|id| !allowed_mobility.contains(&id))
            || q.tariff.terms.is_some()
            || q.tariff.source != PolicySource::Synthetic
        {
            return Err(FareError::Conflict);
        }
        let policy = tariff(&mut tx, t, q.tariff.id, true).await?;
        let now = clock(&mut tx).await?;
        policy.active(RuntimeMode::Sandbox, now)?;
        if policy.tariff != q.tariff {
            return Err(FareError::Conflict);
        }
        let trip = Trip::new(request.0, now)?;
        let id = trip.request.id;
        let acceptance = fare::accept(
            &trip,
            AcceptRequest {
                quote_id: r.quote_id,
                expected_revision: 1,
            },
            q.clone(),
            RuntimeMode::Sandbox,
            now,
        )?;
        sqlx::query("INSERT INTO spector_trips(tenant_id,id,external_ref,request,state,revision,created_at_ms,updated_at_ms) VALUES($1,$2,$3,$4,'requested',1,$5,$5)")
            .bind(t).bind(id).bind(&trip.request.external_ref).bind(Json(&trip.request)).bind(now).execute(&mut *tx).await.map_err(err)?;
        journal(&mut tx, t, &trip, None).await?;
        sqlx::query("INSERT INTO spector_fare_quotes(tenant_id,trip_id,quote_id,tariff_id,issued_at_ms,expires_at_ms,quote) VALUES($1,$2,$3,$4,$5,$6,$7)")
            .bind(t).bind(id).bind(r.quote_id).bind(q.tariff.id).bind(q.issued_at_ms).bind(q.expires_at_ms).bind(Json(&q)).execute(&mut *tx).await.map_err(err)?;
        sqlx::query("INSERT INTO spector_fare_agreements(tenant_id,trip_id,quote_id,acceptance) VALUES($1,$2,$3,$4)")
            .bind(t).bind(id).bind(r.quote_id).bind(Json(acceptance)).execute(&mut *tx).await.map_err(err)?;
        sqlx::query("INSERT INTO spector_mobile_bookings(tenant_id,session_id,booking_id,trip_id,quote_id) VALUES($1,$2,$3,$4,$5)")
            .bind(t).bind(o.session).bind(r.booking_id).bind(id).bind(r.quote_id).execute(&mut *tx).await.map_err(err)?;
        tx.commit().await.map_err(err)?;
        Ok(Booking {
            booking_id: r.booking_id,
            mobility_policy_id,
            trip,
            quote: q,
        })
    }
    async fn mobile_get(&self, o: Owner, id: Uuid) -> Result<Booking, FareError> {
        let mut conn = self.pool.acquire().await.map_err(err)?;
        if mode(&mut conn).await? != RuntimeMode::Sandbox {
            return Err(FareError::ApprovalRequired);
        }
        find(&mut conn, o, id).await
    }
    async fn mobile_active(&self, o: Owner) -> Result<Option<Booking>, FareError> {
        let mut conn = self.pool.acquire().await.map_err(err)?;
        if mode(&mut conn).await? != RuntimeMode::Sandbox {
            return Err(FareError::ApprovalRequired);
        }
        match active_id(&mut conn, o).await? {
            Some(id) => Ok(Some(find(&mut conn, o, id).await?)),
            None => Ok(None),
        }
    }
    async fn mobile_cancel(&self, o: Owner, id: Uuid) -> Result<Booking, FareError> {
        let mut tx = self.pool.begin().await.map_err(err)?;
        lock(&mut tx, o).await?;
        let mut b = find(&mut tx, o, id).await?;
        let t = o.tenant.as_uuid();
        b.trip = load(&mut tx, t, id, true).await?;
        if b.trip.state != TripState::Cancelled {
            let c = Command {
                command_id: Uuid::new_v4(),
                expected_revision: b.trip.revision,
                transition: Action::Cancel {
                    reason: CancellationReason::RiderCancelled,
                },
            };
            let now = clock(&mut tx).await?;
            b.trip = b.trip.transition(&c, now, None)?;
            persist_transition(&mut tx, t, &b.trip, &c).await?;
        }
        tx.commit().await.map_err(err)?;
        Ok(b)
    }
}
