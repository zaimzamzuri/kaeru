# There is nothing in it but the two programs: no shell, no packages.
FROM scratch
ARG TARGETARCH
COPY ${TARGETARCH}/kaeru ${TARGETARCH}/kaeru-service /
# Anybody may put a folder of their own in here, whichever user it runs as.
COPY --chmod=1777 notes /notes
ENV KAERU_DATA=/notes/kaeru PATH=/ HOME=/notes
USER 1000:1000
VOLUME /notes
EXPOSE 22837 22838
ENTRYPOINT ["/kaeru-service", "stay"]
