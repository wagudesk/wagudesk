// Site behaviour (self-hosted: the site's CSP allows no inline or external script).
// Header: solid once the page scrolls; reveal-on-scroll for sections.
const h=document.querySelector('.site-header');const s=()=>h.classList.toggle('scrolled',scrollY>24);s();addEventListener('scroll',s,{passive:true});
const io=new IntersectionObserver(es=>es.forEach(e=>{if(e.isIntersecting){e.target.classList.add('in');io.unobserve(e.target)}}),{rootMargin:'0px 0px -8% 0px'});
document.querySelectorAll('.reveal').forEach(el=>io.observe(el));
const b=document.querySelector('.nav-toggle');b&&b.addEventListener('click',()=>{const o=document.body.classList.toggle('nav-open');b.setAttribute('aria-expanded',o)});
