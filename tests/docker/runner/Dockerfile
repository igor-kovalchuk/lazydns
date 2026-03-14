FROM alpine:3.23
RUN apk add --no-cache bind-tools bash
COPY tests.sh /tests.sh
RUN chmod +x /tests.sh
ENTRYPOINT ["/tests.sh"]
