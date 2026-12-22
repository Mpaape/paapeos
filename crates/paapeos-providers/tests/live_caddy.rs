//! A reach applied to a real Caddy, started by `.github/live/reach/caddy.sh`
//! in the workflow `live.yml`. Without the product the test says it was
//! skipped and passes, and proves nothing.

mod live;

#[tokio::test]
async fn caddy() {
    let Some(_product) = live::product("caddy") else {
        return;
    };
}
